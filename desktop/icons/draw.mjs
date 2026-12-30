// Draws every icon file and the copies of the mark in the README pictures. Run: node desktop/icons/draw.mjs
// The mark is two bevelled corners around a dot, lit from the top left, with no tile behind it.
import { readFileSync, writeFileSync } from "node:fs";
import { crc32, deflateSync } from "node:zlib";

// Top, left, right and bottom faces. The dot matches the top.
const DARK = ["#bbf451", "#9ae600", "#7ccf00", "#5ea500"]; // Tailwind lime 300 to 600
const LIGHT = ["#9ae600", "#7ccf00", "#5ea500", "#497d00"]; // one step darker, for a light taskbar
const NEUTRAL = ["#ffffff", "#e5e5e5", "#c4c4c4", "#a1a1a1"]; // inside the app
const TINTED = ["#000000", "#000000db", "#000000a8", "#00000080"]; // macOS picks the colour
const TILE = "#171717"; // the panels' own black

// Lengths round to whole pixels, so straight edges are sharp at every size. The dot has none.
const shape = (size) => ({
  size,
  stroke: Math.round((size * 8) / 48),
  corner: Math.round((size * 13) / 48),
  arm: Math.round((size * 30) / 48),
  dot: (size * 7) / 48,
  middle: size / 2,
});

const face = (x, y, size) => (x + y < size ? (x > y ? 0 : 1) : x > y ? 2 : 3);

// The second corner is the first turned half way, and each one mirrors across its diagonal.
// Every point therefore folds onto a single arm.
function covers(x, y, { size, stroke, corner, arm }) {
  if (x + y > size) [x, y] = [size - x, size - y];
  const [along, depth] = x > y ? [x, y] : [y, x];
  const tip = stroke / 2;
  if (depth < 0) return false;
  if (along > arm - tip) return Math.hypot(along - arm + tip, depth - tip) < tip;
  if (along > corner) return depth < stroke;
  const reach = Math.hypot(corner - along, corner - depth);
  return reach < corner && reach > corner - stroke;
}

const onTile = (x, y, width) => {
  const radius = width * 0.225;
  const past = (v) => Math.max(radius - v, v - width + radius, 0);
  return Math.hypot(past(x), past(y)) < radius;
};

function draw(size, shades, { margin = 0, tile } = {}) {
  const mark = shape(size);
  const width = size + 2 * margin;
  const grid = Math.min(32, 8192 / width);
  const [ground, ...inks] = [tile ?? "", ...shades].map((hex) =>
    [1, 3, 5, 7].map((i) => parseInt(hex.slice(i, i + 2) || "ff", 16)),
  );
  const rgba = Buffer.alloc(width * width * 4);
  for (let i = 0; i < width * width; i++) {
    const left = (i % width) - margin;
    const top = Math.floor(i / width) - margin;
    const sum = [0, 0, 0, 0];
    for (let j = 0; j < grid * grid; j++) {
      const x = left + ((j % grid) + 0.5) / grid;
      const y = top + (Math.floor(j / grid) + 0.5) / grid;
      let ink;
      if (Math.hypot(x - mark.middle, y - mark.middle) < mark.dot) ink = inks[0];
      else if (covers(x, y, mark)) ink = inks[face(x, y, size)];
      else if (tile && onTile(x + margin, y + margin, width)) ink = ground;
      else continue;
      const [r, g, b, a] = ink;
      [r * a, g * a, b * a, a].forEach((v, c) => (sum[c] += v));
    }
    // A clear pixel keeps the colour next to it. Black would leave a dark rim when scaled.
    const clear = tile ? ground : inks[face(left + 0.5, top + 0.5, size)];
    const ink = sum[3] ? sum.map((v) => v / sum[3]) : clear;
    rgba.set([...ink.slice(0, 3), sum[3] / grid ** 2].map(Math.round), i * 4);
  }
  return rgba;
}

function png(width, rgba) {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const length = Buffer.alloc(4);
    const check = Buffer.alloc(4);
    length.writeUInt32BE(data.length);
    check.writeUInt32BE(crc32(body));
    return Buffer.concat([length, body, check]);
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(width, 4);
  header.set([8, 6], 8);
  const rows = Buffer.alloc(width * (width * 4 + 1));
  for (let y = 0; y < width; y++) rgba.copy(rows, y * (width * 4 + 1) + 1, y * width * 4, (y + 1) * width * 4);
  return Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(rows, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

// Windows can show an uncompressed frame without loading an image decoder.
function bitmap(width, rgba) {
  const stride = Math.ceil(width / 32) * 4;
  const out = Buffer.alloc(40 + width * width * 4 + stride * width);
  out.writeUInt32LE(40, 0);
  out.writeUInt32LE(width, 4);
  out.writeUInt32LE(width * 2, 8);
  out.writeUInt16LE(1, 12);
  out.writeUInt16LE(32, 14);
  for (let i = 0; i < width * width; i++) {
    const x = i % width;
    const row = width - 1 - Math.floor(i / width);
    const [r, g, b, a] = rgba.subarray(i * 4);
    out.set([b, g, r, a], 40 + (row * width + x) * 4);
    if (!a) out[40 + width * width * 4 + row * stride + (x >> 3)] |= 128 >> (x & 7);
  }
  return out;
}

function ico(sizes, shades) {
  const frames = sizes.map((size) => (size < 256 ? bitmap : png)(size, draw(size, shades)));
  const header = Buffer.alloc(6 + 16 * sizes.length);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(sizes.length, 4);
  let offset = header.length;
  sizes.forEach((size, i) => {
    header.set([size, size], 6 + 16 * i);
    header.writeUInt16LE(1, 10 + 16 * i);
    header.writeUInt16LE(32, 12 + 16 * i);
    header.writeUInt32LE(frames[i].length, 14 + 16 * i);
    header.writeUInt32LE(offset, 18 + 16 * i);
    offset += frames[i].length;
  });
  return Buffer.concat([header, ...frames]);
}

// One large frame: macOS 26 rings ready-made small ones in pale grey, and scales this one down cleanly.
function icns(frame) {
  const block = (type, data) => {
    const length = Buffer.alloc(4);
    length.writeUInt32BE(8 + data.length);
    return Buffer.concat([Buffer.from(type), length, data]);
  };
  return block("icns", block("ic10", frame));
}

function svg(size, [top, left, right, bottom]) {
  const { stroke, corner, arm, dot, middle } = shape(size);
  const n = (v) => +v.toFixed(3);
  const tip = stroke / 2;
  const inner = corner - stroke;
  // The cut runs along the diagonal. The side arm reaches just under the other to hide the seam.
  const a = n(corner * (1 - Math.SQRT1_2));
  const b = n(corner - inner * Math.SQRT1_2);
  const lap = size / 160;
  const across =
    `M${a} ${a}A${corner} ${corner} 0 0 1 ${corner} 0H${arm - tip}a${tip} ${tip} 0 0 1 0 ${stroke}` +
    `H${corner}A${inner} ${inner} 0 0 0 ${b} ${b}Z`;
  const down =
    `M${a} ${a}A${corner} ${corner} 0 0 0 0 ${corner}V${arm - tip}a${tip} ${tip} 0 0 0 ${stroke} 0` +
    `V${corner}A${inner} ${inner} 0 0 1 ${b} ${b}L${n(b + lap)} ${n(b - lap)}L${n(a + lap)} ${n(a + lap / 5)}Z`;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${size} ${size}">
  <path fill="${left}" d="${down}"/>
  <path fill="${top}" d="${across}"/>
  <g transform="rotate(180 ${middle} ${middle})">
    <path fill="${right}" d="${down}"/>
    <path fill="${bottom}" d="${across}"/>
  </g>
  <circle cx="${middle}" cy="${middle}" r="${n(dot)}" fill="${top}"/>
</svg>
`;
}

// The README pictures carry copies of the mark: coloured in the diagram, neutral in the app's notification.
function place(file, at, shades) {
  const url = new URL(`../../docs/images/${file}`, import.meta.url);
  const text = readFileSync(url, "utf8");
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const lines = svg(20, shades).trimEnd().split("\n").slice(1, -1);
  const block = new RegExp(`^( *)<g transform="translate\\(${at}\\)">\\r?\\n[\\s\\S]*?\\r?\\n\\1</g>`, "gm");
  const found = text.match(block)?.length ?? 0;
  if (found !== 1) throw new Error(`${file}: expected one mark at translate(${at}), found ${found}`);
  const next = text.replace(block, (_, pad) =>
    [`${pad}<g transform="translate(${at})">`, ...lines.map((line) => pad + line), `${pad}</g>`].join(eol),
  );
  writeFileSync(url, next);
}

const save = (file, data) => writeFileSync(new URL(file, import.meta.url), data);
const tray = [16, 20, 24, 28, 32, 36, 40, 48, 56]; // 100% to 350% display scale
save("icon.ico", ico([...tray, 64, 72, 80, 96, 256], DARK));
save("light.ico", ico(tray, LIGHT));
save("icon.png", png(128, draw(128, DARK)));
// macOS 26 puts any app icon without a tile on pale grey, where these greens are weakest.
save("ScreenAsk.icns", icns(png(1024, draw(640, DARK, { margin: 192, tile: TILE }))));
save("template.png", png(36, draw(32, TINTED, { margin: 2 })));
save("logo.svg", svg(48, DARK));
save("../../ui/logo.svg", svg(20, NEUTRAL));
place("architecture.svg", "433 130", DARK);
place("screenask-demo.svg", "19 18", NEUTRAL);
