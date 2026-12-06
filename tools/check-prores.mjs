// 開発用: ProRes 4444 の書き出しが連番PNG(ストレートアルファ)と同じ絵かを確かめる。
// 1) MOV を ffmpeg で RGBA の PNG に戻して、同じフレームの連番PNGと色・アルファを比べる
// 2) どちらも市松模様の上にストレートアルファとして重ね(AEの「ストレート」と同じ計算)、重ねた結果を比べる
// 使い方: node tools/check-prores.mjs <書き出したMOV> <連番PNGのフォルダ> [フレーム...]
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { decodePng } from "./png.mjs";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const [mov, pngDir, ...fr] = process.argv.slice(2);
const ffdir = join(repo, ".tools/ffmpeg");
const ff = readdirSync(ffdir).sort().map((d) => join(ffdir, d, "bin/ffmpeg.exe")).filter((f) => existsSync(f)).pop();
const pngs = readdirSync(pngDir).filter((f) => f.endsWith(".png")).sort();
const first = Number(/(\d+)\.png$/.exec(pngs[0])[1]);
const frames = fr.length ? fr.map(Number) : [first, first + Math.floor(pngs.length / 2), first + pngs.length - 1];
const tmp = mkdtempSync(join(tmpdir(), "sb-prores-"));
const results = [];
for (const f of frames) {
  const out = join(tmp, `f${f}.png`);
  execFileSync(ff, ["-v", "error", "-y", "-i", mov, "-vf", `select=eq(n\\,${f - first})`, "-frames:v", "1", "-pix_fmt", "rgba", out]);
  const a = decodePng(readFileSync(out));
  const b = decodePng(readFileSync(join(pngDir, `frame_${String(f).padStart(6, "0")}.png`)));
  let colorSum = 0, colorN = 0, alphaSum = 0, alphaMax = 0, compSum = 0, compMax = 0;
  for (let i = 0; i < a.width * a.height; i++) {
    const x = i % a.width, y = Math.floor(i / a.width);
    const checker = ((x >> 4) + (y >> 4)) % 2 ? 230 : 40;
    const aa = a.rgba[i * 4 + 3], ba = b.rgba[i * 4 + 3];
    const da = Math.abs(aa - ba);
    alphaSum += da;
    alphaMax = Math.max(alphaMax, da);
    for (let c = 0; c < 3; c++) {
      // 色は、見えている(アルファがある)画素だけ比べる
      if (ba > 8) {
        colorSum += Math.abs(a.rgba[i * 4 + c] - b.rgba[i * 4 + c]);
        colorN++;
      }
      const ca = (a.rgba[i * 4 + c] * aa + checker * (255 - aa)) / 255;
      const cb = (b.rgba[i * 4 + c] * ba + checker * (255 - ba)) / 255;
      compSum += Math.abs(ca - cb);
      compMax = Math.max(compMax, Math.abs(ca - cb));
    }
  }
  const n = a.width * a.height;
  results.push({ frame: f, size: `${a.width}x${a.height}`, colorMean: +(colorSum / Math.max(1, colorN)).toFixed(3), alphaMean: +(alphaSum / n).toFixed(3), alphaMax, compositeMean: +(compSum / (n * 3)).toFixed(3), compositeMax: +compMax.toFixed(1) });
}
rmSync(tmp, { recursive: true, force: true });
console.log(JSON.stringify(results, null, 1));
