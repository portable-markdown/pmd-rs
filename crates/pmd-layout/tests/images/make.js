// Writes the PNG images that the tests of the PDF writer read.
//
//   bun make.js
//
// The images are written beside this file. Each one is a pattern that the
// tests can work out again. The rows use every filter in turn.

import { deflateSync } from 'node:zlib';

/** Where each pass of an interlaced image starts, and its steps. */
const PASSES = [
  [0, 0, 8, 8],
  [4, 0, 8, 8],
  [0, 4, 4, 8],
  [2, 0, 4, 4],
  [0, 2, 2, 4],
  [1, 0, 2, 2],
  [0, 1, 1, 2],
];

const SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

const bytes = (...parts) => Buffer.concat(parts.map((part) => Buffer.from(part)));

/** A number as `size` bytes, the most significant first. */
function big(value, size) {
  return Array.from({ length: size }, (_, at) => (value >>> (8 * (size - 1 - at))) & 255);
}

function chunk(kind, data = []) {
  const body = bytes(Buffer.from(kind, 'latin1'), data);
  return bytes(big(data.length, 4), body, big(Bun.hash.crc32(body), 4));
}

function paeth(a, b, c) {
  const p = a + b - c;
  const [pa, pb, pc] = [Math.abs(p - a), Math.abs(p - b), Math.abs(p - c)];
  if (pa <= pb && pa <= pc) return a;
  return pb <= pc ? b : c;
}

/** The samples of one row as bytes. */
function pack(samples, depth) {
  if (depth === 16) return samples.flatMap((sample) => big(sample, 2));
  if (depth === 8) return samples;
  const out = new Array(Math.ceil((samples.length * depth) / 8)).fill(0);
  samples.forEach((sample, at) => {
    out[Math.floor((at * depth) / 8)] |= sample << (8 - depth - ((at * depth) % 8));
  });
  return out;
}

/**
 * A PNG image. `pixel(x, y)` gives the samples of a pixel. The filters go
 * from 0 to 4, row after row, and the data is in two IDAT chunks.
 */
function png(width, height, depth, type, pixel, { interlace = false, extra = [] } = {}) {
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[type];
  const step = Math.max(1, Math.floor((channels * depth) / 8));
  const raw = [];
  let row = 0;
  for (const [x0, y0, dx, dy] of interlace ? PASSES : [[0, 0, 1, 1]]) {
    if (x0 >= width || y0 >= height) continue;
    let before = null;
    for (let y = y0; y < height; y += dy) {
      const samples = [];
      for (let x = x0; x < width; x += dx) samples.push(...pixel(x, y));
      const line = pack(samples, depth);
      const filter = row++ % 5;
      raw.push(filter);
      line.forEach((value, at) => {
        const a = at >= step ? line[at - step] : 0;
        const b = before ? before[at] : 0;
        const c = before && at >= step ? before[at - step] : 0;
        const guess = [0, a, b, Math.floor((a + b) / 2), paeth(a, b, c)][filter];
        raw.push((value - guess) & 255);
      });
      before = line;
    }
  }
  const header = [...big(width, 4), ...big(height, 4), depth, type, 0, 0, interlace ? 1 : 0];
  const data = deflateSync(Buffer.from(raw), { level: 9 });
  const half = Math.floor(data.length / 2);
  return bytes(
    SIGNATURE,
    chunk('IHDR', header),
    extra,
    chunk('IDAT', data.subarray(0, half)),
    chunk('IDAT', data.subarray(half)),
    chunk('IEND'),
  );
}

const rgba = (x, y) => [(x * 29 + y * 3) % 256, (y * 31 + x) % 256, (x * y * 7) % 256, (x * 40 + y * 20) % 256];
const rgb = (x, y) => rgba(x, y).slice(0, 3);
const graya16 = (x, y) => [(x * 4099 + y * 257) % 65536, (x * 9000 + y * 5000) % 65536];
const index = (x, y) => [(x + 2 * y) % 4];
const gray1 = (x, y) => [(x ^ y) & 1];

/** Red, green, blue and white, the first three of them not opaque. */
const palette = bytes(
  chunk('PLTE', [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]),
  chunk('tRNS', [0, 128, 255]),
);
/** The colour of one pixel is the colour that is not painted. */
const key = chunk('tRNS', rgb(1, 1).flatMap((sample) => big(sample, 2)));

const files = {
  rgba: png(11, 9, 8, 6, rgba),
  'rgba-interlaced': png(11, 9, 8, 6, rgba, { interlace: true }),
  'graya16-interlaced': png(5, 6, 16, 4, graya16, { interlace: true }),
  palette: png(7, 5, 2, 3, index, { extra: palette }),
  'palette-interlaced': png(7, 5, 2, 3, index, { interlace: true, extra: palette }),
  'rgb-interlaced': png(11, 9, 8, 2, rgb, { interlace: true }),
  'rgb-key': png(4, 4, 8, 2, rgb, { extra: key }),
  'gray1-interlaced': png(13, 10, 1, 0, gray1, { interlace: true }),
};

for (const [name, data] of Object.entries(files)) {
  await Bun.write(`${import.meta.dir}/${name}.png`, data);
}
