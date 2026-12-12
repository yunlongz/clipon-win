import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const iconsDir = path.resolve("e:/my-project/daily-task/clipon-win/src-tauri/icons");
fs.mkdirSync(iconsDir, { recursive: true });

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c ^= buf[i];
    for (let k = 0; k < 8; k++) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const typeBuf = Buffer.from(type, "ascii");
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcInput = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(crcInput), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function encodePNG(width, height, rgba) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const stride = width * 4;
  const raw = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y++) {
    raw[y * (stride + 1)] = 0; // filter none
    rgba.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  }
  const idat = zlib.deflateSync(raw, { level: 9 });
  return Buffer.concat([
    sig,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", idat),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

// Smooth signed distance field helpers for crisp editorial clipboard + paperclip badge icon
function clamp(v, lo, hi) {
  return Math.max(lo, Math.min(hi, v));
}

function sdRoundedBox(px, py, cx, cy, hw, hh, r) {
  const qx = Math.abs(px - cx) - hw + r;
  const qy = Math.abs(py - cy) - hh + r;
  const out = Math.hypot(Math.max(qx, 0), Math.max(qy, 0));
  const inn = Math.min(Math.max(qx, qy), 0);
  return out + inn - r;
}

function renderIcon(size) {
  const buf = Buffer.alloc(size * size * 4);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      // Normalized 0..1 coordinates
      const u = (x + 0.5) / size;
      const v = (y + 0.5) / size;
      const aa = 1.25 / size;

      // Outer squircle dark slate background (#14171C -> #1F242D)
      const dBg = sdRoundedBox(u, v, 0.5, 0.5, 0.44, 0.44, 0.19);
      const aBg = clamp(0.5 - dBg / aa, 0, 1);

      let r = 22 + Math.round(14 * (1 - v));
      let g = 26 + Math.round(16 * (1 - v));
      let b = 33 + Math.round(20 * (1 - v));
      let a = Math.round(aBg * 255);

      if (a > 0) {
        // Clipboard body (warm ivory card #F4F1EA)
        const dBoard = sdRoundedBox(u, v, 0.5, 0.54, 0.24, 0.27, 0.055);
        const aBoard = clamp(0.5 - dBoard / aa, 0, 1);
        if (aBoard > 0) {
          r = Math.round(r * (1 - aBoard) + 244 * aBoard);
          g = Math.round(g * (1 - aBoard) + 241 * aBoard);
          b = Math.round(b * (1 - aBoard) + 234 * aBoard);
        }

        // Top metallic clip clasp (#D97736 amber-terracotta accent like LAN-SOLO editorial dot)
        const dClip = sdRoundedBox(u, v, 0.5, 0.27, 0.12, 0.055, 0.028);
        const aClip = clamp(0.5 - dClip / aa, 0, 1);
        if (aClip > 0) {
          r = Math.round(r * (1 - aClip) + 224 * aClip);
          g = Math.round(g * (1 - aClip) + 112 * aClip);
          b = Math.round(b * (1 - aClip) + 54 * aClip);
        }

        // Three crisp text lines on clipboard (#1B1F27)
        const lines = [
          [0.47, 0.45, 0.13],
          [0.5, 0.55, 0.16],
          [0.44, 0.65, 0.1],
        ];
        for (const [lx, ly, lw] of lines) {
          const dl = sdRoundedBox(u, v, lx, ly, lw, 0.022, 0.011);
          const al = clamp(0.5 - dl / aa, 0, 1);
          if (al > 0) {
            r = Math.round(r * (1 - al) + 28 * al);
            g = Math.round(g * (1 - al) + 33 * al);
            b = Math.round(b * (1 - al) + 42 * al);
          }
        }

        // Signature "clipon." period dot at bottom-right of board
        const dDot = Math.hypot(u - 0.63, v - 0.65) - 0.032;
        const aDot = clamp(0.5 - dDot / aa, 0, 1);
        if (aDot > 0) {
          r = Math.round(r * (1 - aDot) + 224 * aDot);
          g = Math.round(g * (1 - aDot) + 112 * aDot);
          b = Math.round(b * (1 - aDot) + 54 * aDot);
        }
      }

      const idx = (y * size + x) * 4;
      buf[idx] = r;
      buf[idx + 1] = g;
      buf[idx + 2] = b;
      buf[idx + 3] = a;
    }
  }
  return encodePNG(size, size, buf);
}

function encodeICO(pngEntries) {
  const count = pngEntries.length;
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2); // ICO
  header.writeUInt16LE(count, 4);

  const dirEntries = [];
  let offset = 6 + count * 16;
  for (const { size, png } of pngEntries) {
    const entry = Buffer.alloc(16);
    entry[0] = size >= 256 ? 0 : size;
    entry[1] = size >= 256 ? 0 : size;
    entry[2] = 0;
    entry[3] = 0;
    entry.writeUInt16LE(1, 4); // planes
    entry.writeUInt16LE(32, 6); // bpp
    entry.writeUInt32LE(png.length, 8);
    entry.writeUInt32LE(offset, 12);
    dirEntries.push(entry);
    offset += png.length;
  }
  return Buffer.concat([header, ...dirEntries, ...pngEntries.map((e) => e.png)]);
}

const p32 = renderIcon(32);
const p64 = renderIcon(64);
const p128 = renderIcon(128);
const p256 = renderIcon(256);

fs.writeFileSync(path.join(iconsDir, "32x32.png"), p32);
fs.writeFileSync(path.join(iconsDir, "128x128.png"), p128);
fs.writeFileSync(path.join(iconsDir, "128x128@2x.png"), p256);
fs.writeFileSync(path.join(iconsDir, "icon.png"), p256);
fs.writeFileSync(
  path.join(iconsDir, "icon.ico"),
  encodeICO([
    { size: 32, png: p32 },
    { size: 64, png: p64 },
    { size: 128, png: p128 },
    { size: 256, png: p256 },
  ])
);
console.log("Generated Clipon icons successfully.");
