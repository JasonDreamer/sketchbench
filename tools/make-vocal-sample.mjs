// 開発用: 自作の短い歌を、歌声合成ソフトの各形式のファイルにする(テンプレートの素材と check-vocal.mjs が使う)。
// 使い方: node tools/make-vocal-sample.mjs <出力フォルダ> [拡張子...]   (省略すると svp・vsqx・vpr・ustx・ust)
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const Q = 480; // 4分音符のティック数

/** [歌詞, 音の高さ, 長さ(拍)]。歌詞が null は休み。「-」は前の音を伸ばす */
const SONG = [
  [null, 0, 1],
  ["う", 60, 0.5], ["た", 62, 0.5], ["に", 64, 0.5], ["あ", 67, 1], ["わ", 64, 0.5], ["せ", 62, 0.5], ["て", 60, 1],
  [null, 0, 1],
  ["も", 64, 0.5], ["じ", 65, 0.5], ["が", 67, 0.5], ["う", 69, 0.5], ["ご", 67, 0.5], ["く", 65, 0.5], ["よ", 64, 1], ["-", 62, 1],
  [null, 0, 1],
  ["きゃ", 72, 0.5], ["ら", 71, 0.5], ["ら", 69, 0.5], ["らん", 67, 1.5],
];
export const BPM = 120;

export function ufdata() {
  const notes = [], ticks = [], values = [];
  let at = 0;
  for (const [lyric, key, beats] of SONG) {
    const len = beats * Q;
    if (lyric) {
      notes.push({ key, tickOn: at, tickOff: at + len, lyric, phoneme: "" });
      // 入りで少ししゃくり上げ、長い音は後ろ半分にビブラート
      for (let t = 0; t < len; t += 10) {
        const scoop = t < 80 ? -0.8 * (1 - t / 80) : 0;
        const vib = len >= Q && t > len / 2 ? 0.35 * Math.sin(((t - len / 2) / Q) * 2 * Math.PI * 3) : 0;
        ticks.push(at + t);
        values.push(key + scoop + vib);
      }
    }
    at += len;
  }
  return { formatVersion: 1, project: { name: "sample", tracks: [{ name: "Vocal", notes, pitch: { ticks, values, isAbsolute: true } }], timeSignatures: [{ measurePosition: 0, numerator: 4, denominator: 4 }], tempos: [{ tickPosition: 0, bpm: BPM }], measurePrefix: 0 } };
}

/** VOCALOID 4 の形。ライブラリの generateVsqx は Node で全部の音を同じ時刻に書いたので、必要な要素だけを自分で書く */
function vsqx() {
  const { tracks: [t] } = ufdata().project;
  // 音を置けない前置きの小節が1つある(実際のファイルと同じく、その分だけ後ろにずれている)
  const PRE = Q * 4;
  const notes = t.notes.map((n) => `<note><t>${n.tickOn}</t><dur>${n.tickOff - n.tickOn}</dur><n>${n.key}</n><v>64</v><y><![CDATA[${n.lyric}]]></y><p><![CDATA[]]></p></note>`);
  // ピッチベンドは音符からの差。S が幅(半音)、P が -8192〜8191
  const bends = t.pitch.ticks.map((tick, i) => {
    const n = t.notes.find((x) => x.tickOn <= tick && tick < x.tickOff);
    return `<cc><t>${tick}</t><v id="P">${Math.round(((t.pitch.values[i] - n.key) / 2) * 8191)}</v></cc>`;
  });
  return `<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<vsq4 xmlns="http://www.yamaha.co.jp/vocaloid/schema/vsq4/">
<masterTrack><seqName><![CDATA[sample]]></seqName><resolution>480</resolution><preMeasure>1</preMeasure>
<timeSig><m>0</m><nu>4</nu><de>4</de></timeSig><tempo><t>0</t><v>${BPM * 100}</v></tempo></masterTrack>
<vsTrack><tNo>0</tNo><name><![CDATA[Vocal]]></name>
<vsPart><t>${PRE}</t><playTime>${t.notes.at(-1).tickOff}</playTime><cc><t>0</t><v id="S">2</v></cc>${bends.join("")}${notes.join("")}</vsPart></vsTrack>
</vsq4>`;
}

export async function write(dir, formats = ["svp", "vsqx", "vpr", "ustx", "ust"]) {
  const core = await import(pathToFileURL(join(repo, "node_modules/@jsr/sevenc-nanashi__utaformatix-ts/core.js")));
  mkdirSync(dir, { recursive: true });
  const { default: JSZip } = await import("jszip");
  const out = [];
  for (const f of formats) {
    if (f === "vsqx") {
      writeFileSync(join(dir, "song.vsqx"), vsqx());
      out.push(join(dir, "song.vsqx"));
      continue;
    }
    const make = { svp: "generateSvp", vpr: "generateVpr", ustx: "generateUstx", ust: "generateUstZip" }[f];
    const r = await core[make](core.ufDataToProject(JSON.stringify(ufdata())), new core.ConversionParams(true));
    let bytes = Buffer.from(await r.blob.arrayBuffer());
    if (f === "ust") {
      const zip = await JSZip.loadAsync(bytes);
      bytes = await Object.values(zip.files)[0].async("nodebuffer");
    }
    const file = join(dir, `song.${f}`);
    writeFileSync(file, bytes);
    out.push(file);
  }
  return out;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [dir, ...formats] = process.argv.slice(2);
  console.log((await write(dir, formats.length ? formats : undefined)).join("\n"));
}
