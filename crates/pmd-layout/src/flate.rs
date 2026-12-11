//! The compression that PDF and PNG share: zlib streams of deflate data, as
//! RFC 1950 and RFC 1951 specify them.

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order in which a block states the lengths of its code length codes.
const LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];
const END_OF_BLOCK: usize = 256;
const WINDOW: usize = 32768;
const LONGEST: usize = 258;

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // The sums stay below two to the thirty-second over this many bytes.
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

/// Reads bits from the least significant end of each byte.
struct BitReader<'a> {
    data: &'a [u8],
    at: usize,
    buffer: u32,
    count: u32,
}

impl BitReader<'_> {
    /// Reads at most sixteen bits.
    fn bits(&mut self, need: u32) -> Option<u32> {
        while self.count < need {
            self.buffer |= u32::from(*self.data.get(self.at)?) << self.count;
            self.at += 1;
            self.count += 8;
        }
        let value = self.buffer & ((1 << need) - 1);
        self.buffer >>= need;
        self.count -= need;
        Some(value)
    }
}

/// A prefix code, as the number of codes of each length and the symbols in
/// the order of their codes.
struct Code {
    count: [u16; 16],
    symbols: Vec<u16>,
}

impl Code {
    /// Builds the code from the length of each symbol's code. Gives `None`
    /// if the lengths ask for more codes than there are.
    fn new(lengths: &[u8]) -> Option<Code> {
        let mut count = [0u16; 16];
        for &length in lengths {
            count[usize::from(length)] += 1;
        }
        count[0] = 0;
        let mut left = 1i32;
        for &codes in &count[1..] {
            left = (left << 1) - i32::from(codes);
            if left < 0 {
                return None;
            }
        }
        let mut offsets = [0u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + count[length];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[usize::from(offsets[usize::from(length)])] = symbol as u16;
                offsets[usize::from(length)] += 1;
            }
        }
        Some(Code { count, symbols })
    }

    fn read(&self, bits: &mut BitReader<'_>) -> Option<usize> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..16 {
            code |= bits.bits(1)? as i32;
            let count = i32::from(self.count[length]);
            if code - count < first {
                let symbol = self.symbols.get((index + code - first) as usize)?;
                return Some(usize::from(*symbol));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

/// The two codes of a block that uses the codes RFC 1951 fixes.
fn fixed_codes() -> Option<(Code, Code)> {
    let mut lengths = [8u8; 288];
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    Some((Code::new(&lengths)?, Code::new(&[5u8; 30])?))
}

/// The two codes that a block states for itself.
fn stated_codes(bits: &mut BitReader<'_>) -> Option<(Code, Code)> {
    let literals = bits.bits(5)? as usize + 257;
    let distances = bits.bits(5)? as usize + 1;
    let stated = bits.bits(4)? as usize + 4;
    if literals > 286 || distances > 30 {
        return None;
    }
    let mut of_lengths = [0u8; 19];
    for &symbol in &LENGTH_ORDER[..stated] {
        of_lengths[symbol] = bits.bits(3)? as u8;
    }
    let of_lengths = Code::new(&of_lengths)?;
    let mut lengths = vec![0u8; literals + distances];
    let mut at = 0;
    while at < lengths.len() {
        let symbol = of_lengths.read(bits)?;
        let (value, times) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 => (
                *lengths.get(at.checked_sub(1)?)?,
                3 + bits.bits(2)? as usize,
            ),
            17 => (0, 3 + bits.bits(3)? as usize),
            _ => (0, 11 + bits.bits(7)? as usize),
        };
        lengths.get_mut(at..at + times)?.fill(value);
        at += times;
    }
    // A block must be able to end.
    if lengths[END_OF_BLOCK] == 0 {
        return None;
    }
    let (literal, distance) = lengths.split_at(literals);
    Some((Code::new(literal)?, Code::new(distance)?))
}

/// Reads a zlib stream. Gives `None` if it is damaged or cut short.
pub(crate) fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let header = u16::from_be_bytes([*data.first()?, *data.get(1)?]);
    // Deflate, with no preset dictionary.
    if data[0] & 0x0f != 8 || header % 31 != 0 || data[1] & 0x20 != 0 {
        return None;
    }
    let mut bits = BitReader {
        data,
        at: 2,
        buffer: 0,
        count: 0,
    };
    let mut out: Vec<u8> = Vec::with_capacity(data.len() * 3);
    loop {
        let last = bits.bits(1)? == 1;
        let codes = match bits.bits(2)? {
            0 => {
                // Stored bytes start at the next whole byte.
                (bits.buffer, bits.count) = (0, 0);
                let length = usize::from(u16::from_le_bytes([
                    *data.get(bits.at)?,
                    *data.get(bits.at + 1)?,
                ]));
                let check = u16::from_le_bytes([*data.get(bits.at + 2)?, *data.get(bits.at + 3)?]);
                if usize::from(!check) != length {
                    return None;
                }
                out.extend_from_slice(data.get(bits.at + 4..bits.at + 4 + length)?);
                bits.at += 4 + length;
                None
            }
            1 => Some(fixed_codes()?),
            2 => Some(stated_codes(&mut bits)?),
            _ => return None,
        };
        if let Some((literal, distance)) = codes {
            loop {
                let symbol = literal.read(&mut bits)?;
                if symbol < END_OF_BLOCK {
                    out.push(symbol as u8);
                    continue;
                }
                if symbol == END_OF_BLOCK {
                    break;
                }
                let index = symbol - 257;
                let extra = u32::from(*LENGTH_EXTRA.get(index)?);
                let length = usize::from(LENGTH_BASE[index]) + bits.bits(extra)? as usize;
                let index = distance.read(&mut bits)?;
                let extra = u32::from(*DISTANCE_EXTRA.get(index)?);
                let back = usize::from(DISTANCE_BASE[index]) + bits.bits(extra)? as usize;
                let from = out.len().checked_sub(back)?;
                // The copy may run into the bytes it writes.
                for at in from..from + length {
                    out.push(out[at]);
                }
            }
        }
        if last {
            break;
        }
    }
    // The check sum follows at the next whole byte.
    let sum = data.get(bits.at..bits.at + 4)?;
    (u32::from_be_bytes(sum.try_into().ok()?) == adler32(&out)).then_some(out)
}

/// Writes bits from the least significant end of each byte.
#[derive(Default)]
struct BitWriter {
    out: Vec<u8>,
    buffer: u64,
    count: u32,
}

impl BitWriter {
    fn bits(&mut self, value: u32, count: u32) {
        self.buffer |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.buffer as u8);
            self.buffer >>= 8;
            self.count -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.out.push(self.buffer as u8);
        }
        self.out
    }
}

/// The length of each symbol's code in a prefix code that suits how often
/// each symbol is used, with no code longer than `limit` bits.
fn code_lengths(uses: &[u32], limit: u8) -> Vec<u8> {
    let mut uses = uses.to_vec();
    // A code needs two symbols to be complete.
    for symbol in 0..2 {
        if uses.iter().filter(|&&uses| uses > 0).count() < 2 && uses[symbol] == 0 {
            uses[symbol] = 1;
        }
    }
    loop {
        // Each tree node is its weight and its parent. Leaves come first.
        let mut nodes: Vec<(u64, usize)> = Vec::with_capacity(uses.len() * 2);
        let mut open: Vec<usize> = Vec::new();
        let mut leaves = Vec::new();
        for (symbol, &uses) in uses.iter().enumerate() {
            if uses > 0 {
                open.push(nodes.len());
                leaves.push((symbol, nodes.len()));
                nodes.push((u64::from(uses), usize::MAX));
            }
        }
        // Join the two lightest nodes until one is left. Among nodes of one
        // weight the earlier one is taken, so the result is always the same.
        while open.len() > 1 {
            open.sort_by_key(|&node| std::cmp::Reverse((nodes[node].0, node)));
            let (a, b) = (open.pop().unwrap_or(0), open.pop().unwrap_or(0));
            let parent = nodes.len();
            nodes.push((nodes[a].0 + nodes[b].0, usize::MAX));
            (nodes[a].1, nodes[b].1) = (parent, parent);
            open.push(parent);
        }
        let mut lengths = vec![0u8; uses.len()];
        let mut longest = 0;
        for &(symbol, leaf) in &leaves {
            let (mut node, mut depth) = (leaf, 0u8);
            while nodes[node].1 != usize::MAX {
                node = nodes[node].1;
                depth = depth.saturating_add(1);
            }
            lengths[symbol] = depth;
            longest = longest.max(depth);
        }
        if longest <= limit {
            return lengths;
        }
        // Too deep: even the uses out, and build again.
        for uses in uses.iter_mut().filter(|uses| **uses > 0) {
            *uses = (*uses).div_ceil(2);
        }
    }
}

/// The code of each symbol, with its bits in the order they are written.
fn codes(lengths: &[u8]) -> Vec<u32> {
    let mut count = [0u32; 16];
    for &length in lengths {
        count[usize::from(length)] += 1;
    }
    count[0] = 0;
    let mut next = [0u32; 16];
    for length in 1..16 {
        next[length] = (next[length - 1] + count[length - 1]) << 1;
    }
    let assign = |&length: &u8| {
        if length == 0 {
            return 0;
        }
        let code = next[usize::from(length)];
        next[usize::from(length)] += 1;
        code.reverse_bits() >> (32 - u32::from(length))
    };
    lengths.iter().map(assign).collect()
}

/// A copy of earlier bytes, or one byte as it is.
#[derive(Clone, Copy)]
enum Token {
    Byte(u8),
    Copy { length: u16, back: u16 },
}

/// The place of a length or a distance in its table: the last entry that is
/// not above it.
fn place(base: &[u16], value: u16) -> usize {
    base.partition_point(|&base| base <= value) - 1
}

/// Finds the copies: for each place, the longest run of bytes that was seen
/// before, among the latest places that start with the same three bytes.
fn tokens(data: &[u8]) -> Vec<Token> {
    const CHAIN: usize = 48;
    let hash = |at: usize| {
        let key =
            u32::from(data[at]) << 16 | u32::from(data[at + 1]) << 8 | u32::from(data[at + 2]);
        (key.wrapping_mul(0x9e37_79b1) >> 17) as usize
    };
    let mut head = vec![usize::MAX; 1 << 15];
    let mut before = vec![usize::MAX; data.len()];
    let mut tokens = Vec::with_capacity(data.len() / 2);
    let mut at = 0;
    while at < data.len() {
        let (mut best, mut best_back) = (0, 0);
        if at + 3 <= data.len() {
            let longest = LONGEST.min(data.len() - at);
            let mut from = head[hash(at)];
            let mut tries = CHAIN;
            while from != usize::MAX && at - from <= WINDOW && tries > 0 {
                let same = (0..longest).take_while(|&i| data[from + i] == data[at + i]);
                let length = same.count();
                if length > best {
                    (best, best_back) = (length, at - from);
                    if length == longest {
                        break;
                    }
                }
                from = before[from];
                tries -= 1;
            }
        }
        let step = if best >= 3 {
            tokens.push(Token::Copy {
                length: best as u16,
                back: best_back as u16,
            });
            best
        } else {
            tokens.push(Token::Byte(data[at]));
            1
        };
        let end = (at + step).min(data.len().saturating_sub(2));
        for (seen, link) in before.iter_mut().enumerate().take(end).skip(at) {
            let slot = hash(seen);
            *link = std::mem::replace(&mut head[slot], seen);
        }
        at += step;
    }
    tokens
}

/// Writes a zlib stream of `data`, as one block with codes of its own.
pub(crate) fn deflate(data: &[u8]) -> Vec<u8> {
    let tokens = tokens(data);
    let (mut literal_uses, mut distance_uses) = ([0u32; 286], [0u32; 30]);
    literal_uses[END_OF_BLOCK] = 1;
    for token in &tokens {
        match *token {
            Token::Byte(byte) => literal_uses[usize::from(byte)] += 1,
            Token::Copy { length, back } => {
                literal_uses[257 + place(&LENGTH_BASE, length)] += 1;
                distance_uses[place(&DISTANCE_BASE, back)] += 1;
            }
        }
    }
    let literal_lengths = code_lengths(&literal_uses, 15);
    let distance_lengths = code_lengths(&distance_uses, 15);
    let (literal_codes, distance_codes) = (codes(&literal_lengths), codes(&distance_lengths));

    // The lengths of both codes, with runs of one length written short.
    let used = |lengths: &[u8], least: usize| {
        let last = lengths.iter().rposition(|&length| length != 0);
        last.map_or(least, |last| (last + 1).max(least))
    };
    let (literals, distances) = (used(&literal_lengths, 257), used(&distance_lengths, 1));
    let mut lengths = literal_lengths[..literals].to_vec();
    lengths.extend_from_slice(&distance_lengths[..distances]);
    // Each entry is a symbol of the code length code and its extra bits.
    let mut stated: Vec<(usize, u32)> = Vec::new();
    let mut at = 0;
    while at < lengths.len() {
        let value = lengths[at];
        let mut run = lengths[at..].iter().take_while(|&&l| l == value).count();
        at += run;
        if value == 0 {
            while run >= 11 {
                let take = run.min(138);
                stated.push((18, take as u32 - 11));
                run -= take;
            }
            if run >= 3 {
                stated.push((17, run as u32 - 3));
                run = 0;
            }
        } else {
            stated.push((usize::from(value), 0));
            run -= 1;
            while run >= 3 {
                let take = run.min(6);
                stated.push((16, take as u32 - 3));
                run -= take;
            }
        }
        stated.extend((0..run).map(|_| (usize::from(value), 0)));
    }
    let mut stated_uses = [0u32; 19];
    for &(symbol, _) in &stated {
        stated_uses[symbol] += 1;
    }
    let stated_lengths = code_lengths(&stated_uses, 7);
    let stated_codes = codes(&stated_lengths);
    let last = LENGTH_ORDER
        .iter()
        .rposition(|&symbol| stated_lengths[symbol] != 0);
    let shown = last.map_or(4, |last| (last + 1).max(4));

    let mut out = BitWriter::default();
    // Deflate with a window of 32 kilobytes, and the check bits of the header.
    out.bits(0x78, 8);
    out.bits(0x9c, 8);
    out.bits(1, 1);
    out.bits(2, 2);
    out.bits(literals as u32 - 257, 5);
    out.bits(distances as u32 - 1, 5);
    out.bits(shown as u32 - 4, 4);
    for &symbol in &LENGTH_ORDER[..shown] {
        out.bits(u32::from(stated_lengths[symbol]), 3);
    }
    for &(symbol, extra) in &stated {
        out.bits(stated_codes[symbol], u32::from(stated_lengths[symbol]));
        match symbol {
            16 => out.bits(extra, 2),
            17 => out.bits(extra, 3),
            18 => out.bits(extra, 7),
            _ => {}
        }
    }
    let literal = |out: &mut BitWriter, symbol: usize| {
        out.bits(literal_codes[symbol], u32::from(literal_lengths[symbol]));
    };
    for token in &tokens {
        match *token {
            Token::Byte(byte) => literal(&mut out, usize::from(byte)),
            Token::Copy { length, back } => {
                let index = place(&LENGTH_BASE, length);
                literal(&mut out, 257 + index);
                let extra = u32::from(LENGTH_EXTRA[index]);
                out.bits(u32::from(length - LENGTH_BASE[index]), extra);
                let index = place(&DISTANCE_BASE, back);
                out.bits(distance_codes[index], u32::from(distance_lengths[index]));
                let extra = u32::from(DISTANCE_EXTRA[index]);
                out.bits(u32::from(back - DISTANCE_BASE[index]), extra);
            }
        }
    }
    literal(&mut out, END_OF_BLOCK);
    let mut out = out.finish();
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        let pairs = hex.as_bytes().chunks(2);
        let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16);
        pairs.map(|pair| byte(pair).unwrap()).collect()
    }

    /// Bytes with long repeats, short repeats and none, in turn.
    fn sample(length: usize) -> Vec<u8> {
        let mut state = 12345u32;
        let mut next = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as u8
        };
        let mut out = Vec::with_capacity(length);
        while out.len() < length {
            match next() % 4 {
                0 => out.extend((0..next()).map(|_| b'a')),
                1 => out.extend_from_slice(b"the same words again and again. "),
                2 => out.extend((0..next() % 40).map(|i| i.wrapping_mul(7))),
                _ => out.extend((0..next() % 20).map(|_| next())),
            }
        }
        out.truncate(length);
        out
    }

    #[test]
    fn streams_that_another_program_wrote_are_read() {
        // Made with zlib: a block with its own codes, one with the fixed
        // codes, and one of stored bytes.
        let own = bytes(concat!(
            "78da5d92310e43310843afc209a20009498e53a91d3ab655ef5ffc27dc3108d9cf265d3eafefedfdb8cb",
            "f323bd89d6b736b1fa1e4dbcbe4f9341fbd164d681cd2651079e1b8b245363d741a4c9a9839d14dac9a6",
            "0394490d5b04ab2395d4992fdd94914f122943835a8373608bc06d438bd0dde078382f3a24fa017a23fa",
            "31b0c555efd432a29f968e46f4732597117d80de883eae2da25f9716d1afcb91ab079713fd01bd13fd41",
            "46e7ee3baa702ebfa331e7f615c5fae453228107cf7026a708eab8a6efbf9bc39742e8c4dff801c1dbd9",
            "0d"
        ));
        let squares: String = (0..40)
            .map(|i| format!("{i} squared is {}. ", i * i))
            .collect();
        assert_eq!(inflate(&own).unwrap(), squares.as_bytes());
        let fixed = bytes("7801cb48cdc9c957c8402701680308b1");
        assert_eq!(inflate(&fixed).unwrap(), b"hello hello hello hello");
        let stored = bytes("7801010500faff68656c6c6f062c0215");
        assert_eq!(inflate(&stored).unwrap(), b"hello");
        let empty = bytes("789c030000000001");
        assert_eq!(inflate(&empty).unwrap(), b"");
        // A wrong check sum, a cut stream and a wrong header are refused.
        assert_eq!(inflate(&bytes("7801010500faff68656c6c6f062c0216")), None);
        assert_eq!(inflate(&fixed[..fixed.len() - 5]), None);
        assert_eq!(inflate(&bytes("799c030000000001")), None);
        assert_eq!(inflate(&[]), None);
    }

    #[test]
    fn what_is_written_reads_back_and_is_smaller() {
        for length in [0, 1, 2, 3, 4, 100, 1000, 70_000, 200_000] {
            let data = sample(length);
            let packed = deflate(&data);
            assert_eq!(
                inflate(&packed).as_deref(),
                Some(&data[..]),
                "{length} bytes"
            );
            if length >= 1000 {
                assert!(packed.len() < data.len() / 2, "{length} bytes");
            }
        }
        // One byte many times, and every byte once.
        let same = vec![7u8; 100_000];
        assert!(deflate(&same).len() < 500);
        assert_eq!(inflate(&deflate(&same)).unwrap(), same);
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(inflate(&deflate(&all)).unwrap(), all);
        // The same bytes are always written the same way.
        assert_eq!(deflate(&sample(5000)), deflate(&sample(5000)));
    }

    #[test]
    fn no_code_is_longer_than_its_limit() {
        // Uses that double each time make the deepest tree there is.
        let uses: Vec<u32> = (0..30).map(|power| 1 << power).collect();
        let lengths = code_lengths(&uses, 15);
        assert_eq!(lengths.iter().max(), Some(&15));
        assert!(Code::new(&lengths).is_some());
        let lengths = code_lengths(&uses[..19], 7);
        assert!(lengths.iter().all(|&length| (1..=7).contains(&length)));
        // One symbol in use still gives a code that is complete.
        let mut one = [0u32; 30];
        one[5] = 9;
        let lengths = code_lengths(&one, 15);
        assert_eq!(lengths.iter().filter(|&&length| length == 1).count(), 2);
    }
}
