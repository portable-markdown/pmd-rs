const INVALID: u8 = 0xff;

/// Maps each byte to its 6-bit value, or `INVALID`.
const TABLE: [u8; 256] = {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut table = [INVALID; 256];
    let mut i = 0;
    while i < 64 {
        table[alphabet[i] as usize] = i as u8;
        i += 1;
    }
    table
};

/// Decodes padded standard base64, ignoring line breaks.
///
/// On failure returns the byte offset of the first invalid byte, or the input
/// length when the padding or final bits are wrong.
pub(crate) fn decode(s: &str) -> Result<Vec<u8>, usize> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    let (mut quad, mut symbols, mut pads) = (0u32, 0u32, 0usize);
    for (i, &b) in s.as_bytes().iter().enumerate() {
        let value = TABLE[usize::from(b)];
        if value == INVALID {
            match b {
                b'\n' => {}
                b'=' => pads += 1,
                _ => return Err(i),
            }
            continue;
        }
        if pads > 0 {
            return Err(i);
        }
        quad = quad << 6 | u32::from(value);
        symbols += 1;
        if symbols == 4 {
            out.extend_from_slice(&[(quad >> 16) as u8, (quad >> 8) as u8, quad as u8]);
            quad = 0;
            symbols = 0;
        }
    }
    match (symbols, pads) {
        (0, 0) => {}
        (2, 2) if quad & 0xf == 0 => out.push((quad >> 4) as u8),
        (3, 1) if quad & 0x3 == 0 => {
            out.extend_from_slice(&[(quad >> 10) as u8, (quad >> 2) as u8])
        }
        _ => return Err(s.len()),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn decodes_with_padding_and_line_breaks() {
        assert_eq!(decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode("aGVs\nbG8h\n").unwrap(), b"hello!");
        assert_eq!(decode("").unwrap(), b"");
    }

    #[test]
    fn rejects_malformed_input() {
        assert_eq!(decode("aGV$bG8="), Err(3));
        assert_eq!(decode("aGVsbG8"), Err(7), "missing padding");
        assert_eq!(decode("aGVsbG9="), Err(8), "non-zero trailing bits");
        assert_eq!(decode("aG=sbG8="), Err(3), "data after padding");
    }
}
