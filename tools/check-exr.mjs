// 開発用: 連番EXR が、同じ作品の16bit 連番PNG(ストレートアルファ)と同じ絵かを確かめる。
// EXR を ffmpeg で浮動小数のまま読み、PNG から計算した「リニア・プリマルチプライド」の値と比べる(1を超える値は PNG が切り捨てるので除いて数える)。
// 使い方: node tools/check-exr.mjs <EXRのフォルダ> <16bit PNGのフォルダ> [--srgb] [フレーム...]
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const argv = process.argv.slice(2);
const srgb = argv.includes("--srgb");
const [exrDir, pngDir, ...fr] = argv.filter((a) => a !== "--srgb");
const ffdir = join(repo, ".tools/ffmpeg");
const bin = (n) => readdirSync(ffdir).sort().map((d) => join(ffdir, d, `bin/${n}.exe`)).filter((f) => existsSync(f)).pop();
const read = (file, fmt) => execFileSync(bin("ffmpeg"), ["-v", "error", "-i", file, "-f", "rawvideo", "-pix_fmt", fmt, "-"], { maxBuffer: 1 << 30 });
const linear = (x) => (srgb ? x : x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4);
const files = readdirSync(exrDir).filter((f) => f.endsWith(".exr")).sort();
const picked = fr.length ? fr.map((f) => `frame_${String(f).padStart(6, "0")}.exr`) : [files[0], files[files.length >> 1], files[files.length - 1]];
let bad = false;
for (const f of picked) {
  const info = execFileSync(bin("ffprobe"), ["-v", "error", "-show_entries", "stream=width,height,pix_fmt,compression,color_transfer:frame_tags", "-of", "compact=p=0", join(exrDir, f)], { encoding: "utf8" }).trim();
  // G・B・R・A の順の平面。半精度のまま読む(gbrapf32le に直させると、ffmpeg が1を超える値を切り捨てた)
  const half = info.includes("gbrapf16le");
  const raw = read(join(exrDir, f), half ? "gbrapf16le" : "gbrapf32le");
  const e = half ? new Float16Array(raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.length)) : new Float32Array(raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.length));
  const p = read(join(pngDir, f.replace(".exr", ".png")), "rgba64le");
  const n = e.length / 4;
  if (n !== p.length / 8) throw new Error("大きさが違う");
  const plane = [2, 0, 1, 3];
  let sum = 0, max = 0, count = 0, over = 0, top = 0;
  for (let i = 0; i < n; i++) {
    const a = p.readUInt16LE(i * 8 + 6) / 65535;
    for (let c = 0; c < 4; c++) {
      const got = e[plane[c] * n + i];
      top = Math.max(top, got);
      const want = c === 3 ? a : linear(p.readUInt16LE(i * 8 + c * 2) / 65535) * a;
      if (c < 3 && p.readUInt16LE(i * 8 + c * 2) === 65535) {
        if (got > want + 0.001) over++;
        continue;
      }
      const d = Math.abs(got - want);
      sum += d;
      count++;
      max = Math.max(max, d);
    }
  }
  if (max > 0.002) bad = true;
  console.log(`${f}: 差の平均 ${(sum / count).toExponential(2)}、最大 ${max.toExponential(2)}、1を超えて残った値 ${over} 個(最大値 ${top.toFixed(3)}) ${info}`);
}
process.exit(bad ? 1 : 0);
