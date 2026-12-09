// Builds app/app.ico (16..256 px): a blue disc holding a white fan ring and six curved white blades around a
// white hub, so the fan reads as a fan (not a 3-wedge radiation sign, not a 4-arm pinwheel) at 16-32 px. The exe carries it (ApplicationIcon), and
// MainWindow.MakeIcon takes the exe's icon for the window and the tray, so all three show the same art.
// node app/build-icon.mjs   writes app/app.ico and a look-at sheet app/obj/icon-preview.png (light and dark rows)
import { mkdirSync, writeFileSync } from "node:fs";
import { deflateSync } from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const app = dirname(fileURLToPath(import.meta.url));
const SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256];
const DISC = [0x1a, 0x5f, 0xd0]; // white on it = 5.8:1 (WCAG: L = 0.1296, 1.05 / 0.1796 = 5.85)
const BLADE = [0xff, 0xff, 0xff];
const BLADES = 6, R_DISC = 0.97, SWEEP = 0.6, R_DOT = 0.075;

// 32 px and up: rim ring, gap, blades. 16-24 px: the simpler glyph (no ring, a bigger hub, blades less bent),
// since a one-pixel ring and gap only blur there
function layout(size) {
  if (size <= 24) return { ringOut: -1, ringIn: -1, tip: 0.82, hub: 0.3, sweep: 0.45, width: 1.25 };
  const p = 2 / size, ringOut = R_DISC - Math.max(0.05, 1.0 * p), ringIn = ringOut - Math.max(0.08, 1.1 * p);
  const tip = ringIn - Math.max(0.07, 0.9 * p);
  return { ringOut, ringIn, tip, hub: Math.max(0.19, 1.4 * p), sweep: SWEEP, width: tip / 0.7 };
}

// u, v in [-1, 1] (icon edge to edge): 0 outside, 1 disc, 2 ring, blade or hub
function shade(u, v, size) {
  const L = layout(size), r = Math.hypot(u, v);
  if (r > R_DISC) return 0;
  if (r >= L.ringIn && r <= L.ringOut) return 2;
  if (size > 24 && r < R_DOT) return 1; // hub centre, dropped where it would only blur
  if (r <= L.hub) return 2;
  if (r >= L.tip) return 1;
  const t = (r - L.hub) / (L.tip - L.hub);
  let w = (0.05 + 0.17 * t) * L.width; // half width (arc length), wider toward the tip
  if (t > 0.7) { const k = (t - 0.7) / 0.3; w *= Math.sqrt(Math.max(0, 1 - k * k)); } // rounded tip
  const half = w / r, a = Math.atan2(v, u);
  for (let i = 0; i < BLADES; i++) {
    const c = -Math.PI / 2 + (2 * Math.PI * i) / BLADES + L.sweep * t; // centre line bends with radius
    let d = (a - c) % (2 * Math.PI);
    if (d > Math.PI) d -= 2 * Math.PI; else if (d < -Math.PI) d += 2 * Math.PI;
    if (Math.abs(d) <= half) return 2;
  }
  return 1;
}

// straight RGBA, top-down, supersampled
function render(size) {
  const S = size <= 64 ? 8 : 4, px = new Uint8Array(size * size * 4);
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
    let r = 0, g = 0, b = 0, n = 0;
    for (let sy = 0; sy < S; sy++) for (let sx = 0; sx < S; sx++) {
      const k = shade(((x + (sx + 0.5) / S) / size) * 2 - 1, ((y + (sy + 0.5) / S) / size) * 2 - 1, size);
      if (!k) continue;
      const c = k === 2 ? BLADE : DISC;
      r += c[0]; g += c[1]; b += c[2]; n++;
    }
    const o = (y * size + x) * 4;
    if (n) { px[o] = Math.round(r / n); px[o + 1] = Math.round(g / n); px[o + 2] = Math.round(b / n); }
    px[o + 3] = Math.round((255 * n) / (S * S));
  }
  return px;
}

const CRC = new Int32Array(256).map((_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c; });
const crc32 = (b) => { let c = -1; for (const x of b) c = CRC[(c ^ x) & 255] ^ (c >>> 8); return (c ^ -1) >>> 0; };
function chunk(type, data) {
  const out = Buffer.alloc(12 + data.length), t = Buffer.from(type, "ascii");
  out.writeUInt32BE(data.length, 0); t.copy(out, 4); data.copy(out, 8);
  out.writeUInt32BE(crc32(Buffer.concat([t, data])), 8 + data.length);
  return out;
}
function png(w, h, px) {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 6;
  const raw = Buffer.alloc(h * (w * 4 + 1));
  for (let y = 0; y < h; y++) Buffer.from(px.buffer, px.byteOffset + y * w * 4, w * 4).copy(raw, y * (w * 4 + 1) + 1);
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw, { level: 9 })), chunk("IEND", Buffer.alloc(0))]);
}
// 32 bpp DIB frame: header, bottom-up BGRA, AND mask (1 = transparent)
function dib(size, px) {
  const maskRow = Math.ceil(size / 32) * 4, xor = size * size * 4, out = Buffer.alloc(40 + xor + maskRow * size);
  out.writeUInt32LE(40, 0); out.writeInt32LE(size, 4); out.writeInt32LE(size * 2, 8); out.writeUInt16LE(1, 12); out.writeUInt16LE(32, 14);
  out.writeUInt32LE(xor + maskRow * size, 20);
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
    const s = (y * size + x) * 4, d = 40 + ((size - 1 - y) * size + x) * 4;
    out[d] = px[s + 2]; out[d + 1] = px[s + 1]; out[d + 2] = px[s]; out[d + 3] = px[s + 3];
    if (px[s + 3] === 0) out[40 + xor + (size - 1 - y) * maskRow + (x >> 3)] |= 0x80 >> (x & 7);
  }
  return out;
}

const frames = SIZES.map((s) => ({ s, px: render(s) }));
const blobs = frames.map(({ s, px }) => (s >= 128 ? png(s, s, px) : dib(s, px)));
const head = Buffer.alloc(6 + 16 * SIZES.length);
head.writeUInt16LE(0, 0); head.writeUInt16LE(1, 2); head.writeUInt16LE(SIZES.length, 4);
let off = head.length;
SIZES.forEach((s, i) => {
  const e = 6 + 16 * i;
  head[e] = s >= 256 ? 0 : s; head[e + 1] = s >= 256 ? 0 : s;
  head.writeUInt16LE(1, e + 4); head.writeUInt16LE(32, e + 6);
  head.writeUInt32LE(blobs[i].length, e + 8); head.writeUInt32LE(off, e + 12);
  off += blobs[i].length;
});
writeFileSync(join(app, "app.ico"), Buffer.concat([head, ...blobs]));

// look-at sheet: 16 px x16, 32 px x8, 256 px x1; top row on white, bottom row on #202020
const W = 768, H = 512, sheet = new Uint8Array(W * H * 4);
for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
  const o = (y * W + x) * 4, bg = y < 256 ? 255 : 0x20, col = Math.floor(x / 256);
  const f = frames.find((q) => q.s === [16, 32, 256][col]), sc = 256 / f.s;
  const s = (Math.floor((y % 256) / sc) * f.s + Math.floor((x % 256) / sc)) * 4, a = f.px[s + 3] / 255;
  for (let c = 0; c < 3; c++) sheet[o + c] = Math.round(f.px[s + c] * a + bg * (1 - a));
  sheet[o + 3] = 255;
}
mkdirSync(join(app, "obj"), { recursive: true });
writeFileSync(join(app, "obj", "icon-preview.png"), png(W, H, sheet));
console.log(`app.ico ${SIZES.join(",")} px, ${off} bytes`);
