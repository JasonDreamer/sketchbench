// 開発用: すべての形式と主な設定で書き出し、ffprobe で中身を、1枚目と連番PNG の差で絵を確かめる。
// 作品は tests/works の blend(透明あり)と clips(音声あり)を一時の作業フォルダに写して使う。
// 使い方: node tools/check-formats.mjs [--keep]   (先に開発ビルドのアプリを閉じる)
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const ffdir = join(repo, ".tools/ffmpeg");
const bin = (n) => readdirSync(ffdir).sort().map((d) => join(ffdir, d, `bin/${n}.exe`)).filter((f) => existsSync(f)).pop();
const exe = join(repo, "app/target/debug/sketchbench.exe");
if (execFileSync("tasklist", ["/FI", "IMAGENAME eq sketchbench.exe", "/FO", "CSV", "/NH"], { encoding: "utf8" }).includes("sketchbench.exe")) {
  console.error("sketchbench.exe が起動している。閉じてから実行する");
  process.exit(2);
}
const ws = mkdtempSync(join(tmpdir(), "sb-formats-"));
mkdirSync(join(ws, "works"));
for (const w of ["blend", "clips"]) cpSync(join(repo, "tests/works", w), join(ws, "works", w), { recursive: true });
mkdirSync(join(ws, "works/clips/assets"), { recursive: true });
execFileSync(bin("ffmpeg"), ["-v", "error", "-f", "lavfi", "-i", "sine=f=440:r=48000:d=3", "-ac", "2", join(ws, "works/clips/assets/beat.wav")]);

// [設定, 期待する値]。期待値は ffprobe の値と比べる(video: コーデック/ピクセル形式、n: フレーム数、audio: 音声のコーデック、alpha: 透明の作品)
const V = (format, o, want) => [{ work: want.alpha ? "blend" : "clips", from: 0, to: 60, format, ...o }, want];
const cases = [
  V("mp4", {}, { v: "h264", audio: "aac", n: 60, tol: 6 }),
  V("mp4", { quality: "low", fps: 15 }, { v: "h264", audio: "aac", n: 30, rate: "15/1", tol: 12 }),
  V("mp4", { scale: 0.5 }, { v: "h264", size: "240x136", audio: "aac", n: 60 }),
  V("mp4", { codec: "h265", audio: false }, { v: "hevc", pix: "yuv420p", audio: null, n: 60, tol: 6 }),
  V("mp4", { codec: "h265", depth: 10 }, { v: "hevc", pix: "yuv420p10le", audio: "aac", n: 60, tol: 6 }),
  V("mp4", { codec: "av1", depth: 10, bitrate: 4 }, { v: "av1", pix: "yuv420p10le", audio: "aac", n: 60, tol: 6 }),
  V("webm", {}, { v: "vp9", audio: "opus", n: 60, tol: 6 }),
  V("webm", { quality: "max" }, { v: "vp9", n: 60, alpha: true, tol: 6 }),
  V("webm", { codec: "av1" }, { v: "av1", audio: "opus", n: 60, tol: 6 }),
  V("prores", {}, { v: "prores", profile: "4444", n: 60, alpha: true, tol: 3 }),
  V("prores", { scale: 0.5 }, { v: "prores", n: 60, alpha: true, size: "240x136" }),
  ...[["4444xq", "XQ"], ["422hq", "HQ"], ["422", "Standard"], ["422lt", "LT"], ["422proxy", "Proxy"]].map(([codec, profile]) => V("prores", { codec }, { v: "prores", profile, audio: "pcm_s24le", n: 60, tol: 6 })),
  ...["hqx", "444", "hq", "sq", "lb"].map((codec) => V("dnxhr", { codec }, { v: "dnxhd", profile: `DNXHR ${codec.toUpperCase()}`, audio: "pcm_s24le", n: 60, tol: 8 })),
  V("gif", { fps: 15 }, { v: "gif", n: 30, tol: 12 }),
  V("gif", { repeat: false, dither: "ordered", quality: "low", scale: 0.5 }, { v: "gif", n: 60, size: "240x135" }),
  V("gif", {}, { v: "gif", n: 60, alpha: true }),
  V("webp", { quality: "max" }, { magic: true }),
  V("webp", {}, { magic: true, alpha: true }),
  V("apng", {}, { v: "apng", pix: "rgba", n: 60, alpha: true, tol: 0.01 }),
  V("jpeg", { quality: "max" }, { v: "mjpeg", files: 60, tol: 3 }),
  V("jpeg", { still: true, from: 7, scale: 0.5 }, { v: "mjpeg", size: "240x135", single: true }),
  V("tiff", { depth: 16 }, { v: "tiff", pix: "rgba64le", files: 60, alpha: true, tol: 0.6 }),
  V("png", { fps: 10, depth: 16 }, { v: "png", files: 20, tol: 0.6 }),
  V("png", { still: true }, { v: "png", single: true, tol: 0.01 }),
  V("exr", { still: true }, { v: "exr", single: true, alpha: true }),
  V("wav", {}, { audio: "pcm_s24le", seconds: 2 }),
  V("wav", { depth: 32, loudness: { lufs: -14 } }, { audio: "pcm_f32le", seconds: 2 }),
  V("flac", {}, { audio: "flac", seconds: 2 }),
  V("mp3", { quality: "max" }, { audio: "mp3", seconds: 2 }),
];

const client = await mcp();
const ref = {};
for (const w of ["blend", "clips"]) ref[w] = JSON.parse(await client.call("export", { work: w, format: "png", from: 0, to: 1 })).path;
let failed = 0;
for (const [opt, want] of cases) {
  const name = Object.entries(opt).filter(([k]) => !["work", "from", "to"].includes(k)).map(([k, v]) => (k === "format" ? v : `${k}=${typeof v === "object" ? JSON.stringify(v) : v}`)).join(" ");
  const problems = [];
  let note = "";
  const text = await client.call("export", opt);
  try {
    const { path, seconds } = JSON.parse(text);
    const dir = statSync(path).isDirectory();
    if (want.files && (!dir || readdirSync(path).length !== want.files)) problems.push(`ファイル数 ${dir ? readdirSync(path).length : "(1つのファイル)"}`);
    if (want.single && dir) problems.push("フォルダになっている");
    const file = dir ? join(path, readdirSync(path).sort()[0]) : path;
    const bytes = dir ? readdirSync(path).reduce((n, f) => n + statSync(join(path, f)).size, 0) : statSync(path).size;
    note = `${seconds.toFixed(1)}秒 ${(bytes / 1024).toFixed(0)}KB`;
    const eq = (label, got, exp) => exp !== undefined && got !== exp && problems.push(`${label} が ${got}(期待 ${exp})`);
    if (!want.magic) {
      const info = JSON.parse(execFileSync(bin("ffprobe"), ["-v", "error", "-count_frames", "-show_streams", "-show_format", "-of", "json", file], { encoding: "utf8" }));
      const v = info.streams.find((x) => x.codec_type === "video"), a = info.streams.find((x) => x.codec_type === "audio");
      eq("映像", v?.codec_name, want.v);
      eq("形", v?.pix_fmt, want.pix);
      eq("種類", v?.profile, want.profile);
      eq("音声", a?.codec_name ?? null, want.audio);
      eq("fps", v?.r_frame_rate, want.rate);
      if (want.n) eq("フレーム数", Number(v?.nb_read_frames), want.n);
      if (want.size) eq("大きさ", `${v?.width}x${v?.height}`, want.size);
      if (want.seconds && Math.abs(Number(info.format.duration) - want.seconds) > 0.06) problems.push(`長さ ${info.format.duration}`);
      if (["h264", "hevc", "av1", "vp9", "prores", "dnxhd"].includes(v?.codec_name) && opt.codec !== undefined) eq("色", v.color_space, "bt709");
    }
    // 1枚目を黒の上に重ねて PNG と比べる(255階調の平均差)
    if (want.tol !== undefined) {
      const ms = (f) => {
        const dec = f.endsWith(".webm") && want.alpha ? ["-c:v", "libvpx-vp9"] : [];
        const r = spawnSync(bin("ffmpeg"), ["-v", "error", ...dec, "-i", f, "-frames:v", "1", "-vf", "scale=in_range=auto,format=rgba", "-f", "rawvideo", "-"], { maxBuffer: 1 << 28 });
        if (r.status) throw new Error(String(r.stderr).slice(0, 200));
        return r.stdout;
      };
      const x = ms(file), y = ms(join(ref[opt.work], "frame_000000.png"));
      let d = 0;
      if (x.length !== y.length) problems.push("絵の大きさが違う");
      else for (let i = 0; i < x.length; i += 4) for (let c = 0; c < 3; c++) d += Math.abs((x[i + c] * x[i + 3] - y[i + c] * y[i + 3]) / 255);
      d /= (x.length / 4) * 3;
      note += ` 差 ${d.toFixed(2)}`;
      if (d > want.tol) problems.push(`絵の差が大きい(許容 ${want.tol})`);
    }
  } catch (e) {
    problems.push(String(text).slice(0, 300) + " " + String(e.message).slice(0, 200));
  }
  if (problems.length) failed++;
  console.log(`${problems.length ? "NG  " : "OK  "} ${name.padEnd(46)} ${note}${problems.length ? "\n       " + problems.join("\n       ") : ""}`);
}
client.close();
console.log(`${cases.length - failed}/${cases.length} 通過`);
const left = ["blend", "clips"].flatMap((w) => readdirSync(join(ws, "works", w, "renders"))).filter((f) => f.includes(".part"));
if (left.length) console.log(`一時ファイルが残っている: ${left.join(", ")}`);
try {
  execFileSync("powershell", ["-NoProfile", "-Command", `Get-Process sketchbench -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq '${exe}' } | Stop-Process -Force`]);
} catch {}
if (process.argv.includes("--keep")) console.log(ws);
else rmSync(ws, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
process.exit(failed || left.length ? 1 : 0);

async function mcp() {
  const child = spawn(join(repo, "app/target/debug/sb.exe"), ["mcp"], { stdio: ["pipe", "pipe", "inherit"], env: { ...process.env, SB_WORKSPACE: ws } });
  const waiting = new Map();
  createInterface({ input: child.stdout }).on("line", (line) => {
    let m;
    try { m = JSON.parse(line); } catch { return; }
    if (m.id != null) { waiting.get(m.id)?.(m); waiting.delete(m.id); }
  });
  let id = 0;
  const req = (method, params) => new Promise((res) => {
    waiting.set(++id, res);
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
  await req("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "check-formats", version: "0" } });
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
  return {
    call: async (name, a) => {
      const r = await req("tools/call", { name, arguments: a });
      return (r.result?.content ?? []).map((p) => p.text ?? "").join("") || JSON.stringify(r.error ?? null);
    },
    close: () => { child.stdin.end(); child.kill(); },
  };
}
