// 書き出しの設定(レンダーキューに積む)と、キューの一覧。
// 解像度は複数選べ、選んだ数だけキューに積む(16:9 と 9:16 などを一度に書き出す)。
// 最後に使った設定と、名前を付けた設定は localStorage に残す(作品をまたいで使う)。
import { createMemo, createSignal, For, Show, type JSX } from "solid-js";
import { createStore, unwrap } from "solid-js/store";
import { invoke } from "@tauri-apps/api/core";
import type { ProjectLike } from "./timeline-model";

type Size = { key: string; label: string; w: number; h: number };
export type QueueItem = {
  id: string;
  state: "waiting" | "running" | "done" | "failed" | "canceled";
  options: {
    work: string; format: string; codec?: string; quality?: string; bitrate?: number; fps?: number; scale?: number; still?: boolean;
    width?: number; height?: number; name?: string; from?: number; to?: number; depth?: number; timing?: boolean; motionBlur?: { samples: number };
  };
  job?: string;
  done: number;
  total: number;
  path?: string;
  error?: string;
  elapsed: number;
  loudness?: { before: { lufs: number; truePeakDb: number }; after: { lufs: number; truePeakDb: number }; gainDb: number };
};

const PRESETS: Omit<Size, "key">[] = [
  { label: "4K UHD", w: 3840, h: 2160 },
  { label: "フルHD", w: 1920, h: 1080 },
  { label: "縦 9:16", w: 1080, h: 1920 },
  { label: "正方形", w: 1080, h: 1080 },
];

type Choice = [value: string, label: string];
interface FormatDef {
  label: string;
  hint: string;
  /** コーデックや種類。先頭が既定 */
  codecs?: Choice[];
  /** 使える色深度(コーデックで変わるものは関数)。先頭が既定 */
  depths?: (codec: string) => Choice[];
  alphas?: (codec: string) => Choice[];
  quality?: boolean;
  bitrate?: boolean;
  scale?: boolean;
  repeat?: boolean;
  sound?: boolean;
  sequence?: boolean;
  audioOnly?: boolean;
}

const STRAIGHT: Choice = ["straight", "あり(ストレート)"];
/** ほかのソフトで重ねる用途でなければ、アルファの種類は書かない */
const CLEAR: Choice = ["straight", "あり"];
const NONE: Choice = ["none", "なし(黒の上に重ねる)"];
const bits = (...n: number[]): Choice[] => n.map((b) => [String(b), `${b}bit`]);

/** 形式と、それぞれで選べる設定。値と既定は app/src/formats.rs と揃える(間違っていればキューに積むときに断られる) */
const FORMATS: Record<string, FormatDef> = {
  mp4: {
    label: "MP4", hint: "投稿・確認用。どこでも再生できるのは H.264。H.265 と AV1 は同じ画質で小さくなります。",
    codecs: [["h264", "H.264"], ["h265", "H.265(HEVC)"], ["av1", "AV1"]],
    depths: (c) => (c === "h264" ? [] : bits(8, 10)), quality: true, bitrate: true, scale: true, sound: true,
  },
  webm: {
    label: "WebM", hint: "Webページ・配信ソフト用。VP9 は透明にできます。",
    codecs: [["vp9", "VP9"], ["av1", "AV1"]],
    depths: (c) => (c === "av1" ? bits(8, 10) : []), alphas: (c) => (c === "vp9" ? [CLEAR, NONE] : []), quality: true, bitrate: true, scale: true, sound: true,
  },
  prores: {
    label: "ProRes(MOV)", hint: "編集ソフトへ渡す用。透明にできるのは 4444 と 4444 XQ です。",
    codecs: [["4444", "4444"], ["4444xq", "4444 XQ"], ["422hq", "422 HQ"], ["422", "422"], ["422lt", "422 LT"], ["422proxy", "422 Proxy"]],
    alphas: (c) => (c.startsWith("4444") ? [STRAIGHT, NONE] : []), scale: true, sound: true,
  },
  dnxhr: {
    label: "DNxHR(MOV)", hint: "編集ソフトへ渡す用。HQX と 444 は 10bit で、階調が滑らかです。",
    codecs: [["hqx", "HQX(4:2:2 10bit)"], ["444", "444(4:4:4 10bit)"], ["hq", "HQ(8bit)"], ["sq", "SQ(8bit)"], ["lb", "LB(軽い)"]], scale: true, sound: true,
  },
  gif: { label: "GIF", hint: "256色まで。「縮小」とフレームレートを下げると、ファイルが小さくなります。", alphas: () => [CLEAR, NONE], quality: true, scale: true, repeat: true },
  webp: { label: "アニメーションWebP", hint: "GIF より色が多く、小さくなります。画質「最高」は可逆圧縮です。", alphas: () => [CLEAR, NONE], quality: true, scale: true, repeat: true },
  apng: { label: "APNG", hint: "劣化なしのアニメーション画像です。ファイルは大きめになります。", alphas: () => [CLEAR, NONE], scale: true, repeat: true },
  png: { label: "PNG", hint: "劣化なし。1フレームずつファイルにします。", depths: () => bits(8, 16), alphas: () => [STRAIGHT, ["premultiplied", "あり(プリマルチプライド)"], NONE], sequence: true },
  jpeg: { label: "JPEG", hint: "透明にはできません。", quality: true, scale: true, sequence: true },
  tiff: { label: "TIFF", hint: "劣化なし。写真のソフトや印刷向けです。", depths: () => bits(8, 16), alphas: () => [STRAIGHT, NONE], scale: true, sequence: true },
  exr: { label: "EXR", hint: "浮動小数で、1を超える明るさも残ります。Blender や DaVinci での合成向けです。", depths: () => [["16", "16bit(半精度)"], ["32", "32bit"]], alphas: () => [["premultiplied", "あり(プリマルチプライド)"], NONE], sequence: true },
  wav: { label: "WAV", hint: "劣化なしの音声。48kHz ステレオです。", depths: () => [["24", "24bit"], ["16", "16bit"], ["32", "32bit 浮動小数"]], sound: true, audioOnly: true },
  flac: { label: "FLAC", hint: "劣化なしで、WAV より小さい音声です。", depths: () => bits(24, 16), sound: true, audioOnly: true },
  mp3: { label: "MP3", hint: "小さい音声です。", quality: true, sound: true, audioOnly: true },
  timing: { label: "タイミングデータ", hint: "マーカー・拍・イベント・クリップを、AE 用(.jsx)と Blender 用(.py)のスクリプトにします。" },
};
const GROUPS: [string, string[]][] = [
  ["動画", ["mp4", "webm", "prores", "dnxhr"]],
  ["アニメーション画像", ["gif", "webp", "apng"]],
  ["連番・静止画", ["png", "jpeg", "tiff", "exr"]],
  ["音声だけ", ["wav", "flac", "mp3"]],
  ["データ", ["timing"]],
];
const QUALITY: Choice[] = [["low", "低"], ["medium", "中"], ["high", "高"], ["max", "最高"]];

/** 保存する設定(範囲は作品ごとに違うので入れない) */
interface Settings {
  format: string;
  /** 形式ごとに選んだ値。なければ先頭(既定) */
  codec: Record<string, string>;
  depth: Record<string, string>;
  alpha: Record<string, string>;
  transfer: string;
  quality: string;
  bitrate: string;
  fps: string;
  scale: string;
  repeat: boolean;
  dither: string;
  audio: boolean;
  lufs: string;
  sizes: string[];
  cw: string;
  ch: string;
  samples: string;
  shutter: string;
  timing: boolean;
}
const DEFAULTS: Settings = {
  format: "mp4", codec: {}, depth: {}, alpha: {}, transfer: "linear", quality: "high", bitrate: "", fps: "", scale: "100", repeat: true, dither: "diffusion",
  audio: true, lufs: "0", sizes: ["own"], cw: "", ch: "", samples: "1", shutter: "180", timing: false,
};
const LAST = "sb.export.last", SAVED = "sb.export.presets";
function load<T>(key: string, fallback: T): T {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "null") ?? fallback;
  } catch {
    return fallback;
  }
}
const copy = (s: Partial<Settings>): Settings => JSON.parse(JSON.stringify({ ...DEFAULTS, ...s }));

export function ExportForm(props: { work: string; project: ProjectLike; frame: () => number; close: () => void; added: (n: number) => void; fail: (e: unknown) => void }) {
  const initial = copy(load<Partial<Settings>>(LAST, {}));
  if (!FORMATS[initial.format]) initial.format = "mp4";
  const [s, set] = createStore<Settings>(initial);
  const [presets, setPresets] = createSignal(load<Record<string, Partial<Settings>>>(SAVED, {}));
  const [picked, setPicked] = createSignal("");
  const [presetName, setPresetName] = createSignal("");
  const p = () => props.project;
  const [range, setRange] = createSignal(p().loop ? "loop" : "all");
  const [custom, setCustom] = createStore({ from: "0", to: String(p().duration) });
  const [loud, setLoud] = createSignal<{ lufs?: number; truePeakDb?: number; audio?: boolean } | null>(null);
  invoke<any>("measure_loudness").then(setLoud, () => setLoud(null));

  const def = () => FORMATS[s.format];
  const codec = () => s.codec[s.format] ?? def().codecs?.[0][0] ?? "";
  const depths = () => def().depths?.(codec()) ?? [];
  const alphas = () => def().alphas?.(codec()) ?? [];
  // 前に選んだ値が今のコーデックで使えなければ、既定に戻す
  const choose = (list: Choice[], v: string | undefined) => (list.some((c) => c[0] === v) ? v! : list[0]?.[0]);
  const depth = () => choose(depths(), s.depth[s.format]);
  const alpha = () => choose(alphas(), s.alpha[s.format]);
  const still = () => range() === "still" && !!def().sequence;
  const draws = () => s.format !== "timing" && !def().audioOnly;
  const silent = () => loud()?.audio === false;

  const fps = () => p().fps[0] / p().fps[1];
  const fpsChoices = createMemo<Choice[]>(() => {
    const own = fps();
    const list = [60, 50, 30, 25, 24, 15, 12, 10, 8].filter((f) => f < own - 0.1);
    return [["", `作品と同じ(${Number(own.toFixed(3))} fps)`], ...list.map((f): Choice => [String(f), `${f} fps`])];
  });
  // 終わりのないマーカーは、次のマーカーか尺の終わりまで(ランタイムの section と同じ)
  const markerEnd = (i: number) => {
    const ms = p().markers ?? [];
    return ms[i].end ?? Math.min(p().duration, ...ms.filter((m) => m.start > ms[i].start).map((m) => m.start));
  };
  const own = (): Size => ({ key: "own", label: "作品の設定", w: p().width ?? 1920, h: p().height ?? 1080 });
  const sizes = (): Size[] => [own(), ...PRESETS.filter((x) => x.w !== own().w || x.h !== own().h).map((x) => ({ ...x, key: `${x.w}x${x.h}` }))];
  const span = (): { from?: number; to?: number } => {
    const r = range();
    if (r === "loop" && p().loop) return { from: p().loop!.start, to: p().loop!.end };
    if (r.startsWith("m:")) return { from: p().markers![Number(r.slice(2))].start, to: markerEnd(Number(r.slice(2))) };
    if (r === "custom") return { from: Number(custom.from), to: Number(custom.to) };
    if (still()) return { from: Math.min(p().duration - 1, Math.floor(props.frame())) };
    return {};
  };

  const savePreset = () => {
    const name = presetName().trim();
    if (!name) return;
    const next = { ...presets(), [name]: copy(unwrap(s)) };
    localStorage.setItem(SAVED, JSON.stringify(next));
    setPresets(next);
    setPicked(name);
    setPresetName("");
  };
  const removePreset = () => {
    const { [picked()]: _, ...rest } = presets();
    localStorage.setItem(SAVED, JSON.stringify(rest));
    setPresets(rest);
    setPicked("");
  };
  const applyPreset = (name: string) => {
    setPicked(name);
    const v = presets()[name];
    if (v) set(copy(v));
  };

  const submit = async (ev: SubmitEvent) => {
    ev.preventDefault();
    localStorage.setItem(LAST, JSON.stringify(unwrap(s)));
    const d = def();
    const common = { ...span(), ...(still() ? { still: true } : {}) };
    if (s.format === "timing") {
      try {
        const r = await invoke<{ files: string[] }>("export_timing", { from: common.from, to: common.to });
        await invoke("reveal", { path: r.files[0] });
        props.close();
      } catch (e) {
        props.fail(e);
      }
      return;
    }
    const base: Record<string, unknown> = { work: props.work, format: s.format, ...common };
    if (d.codecs) base.codec = codec();
    if (depth()) base.depth = Number(depth());
    if (alpha()) base.alpha = alpha();
    if (s.format === "exr") base.transfer = s.transfer;
    if (d.bitrate && s.quality === "bitrate") base.bitrate = Number(s.bitrate);
    else if (d.quality) base.quality = s.quality === "bitrate" ? "high" : s.quality;
    if (d.repeat) base.repeat = s.repeat;
    if (s.format === "gif") base.dither = s.dither;
    const sounding = d.sound && (d.audioOnly || s.audio);
    if (d.sound && !d.audioOnly) base.audio = s.audio;
    if (sounding && Number(s.lufs)) base.loudness = { lufs: Number(s.lufs), truePeak: -1 };
    let items = [base];
    if (draws()) {
      if (s.fps && !still() && fpsChoices().some((c) => c[0] === s.fps)) base.fps = Number(s.fps);
      if (d.scale && Number(s.scale) < 100) base.scale = Number(s.scale) / 100;
      if (Number(s.samples) > 1) base.motionBlur = { samples: Number(s.samples), shutter: Math.min(360, Math.max(1, Number(s.shutter) || 180)) / 360 };
      if (s.timing) base.timing = true;
      const list: { w: number; h: number; name?: string }[] = sizes().filter((x) => s.sizes.includes(x.key)).map((x) => ({ w: x.w, h: x.h, name: x.key === "own" ? undefined : x.key }));
      if (Number(s.cw) > 0 && Number(s.ch) > 0) list.push({ w: Number(s.cw), h: Number(s.ch), name: `${s.cw}x${s.ch}` });
      if (list.length === 0) return props.fail("書き出す大きさを1つ以上選んでください");
      items = list.map((x) => ({ ...base, width: x.w, height: x.h, name: list.length > 1 ? x.name ?? `${x.w}x${x.h}` : x.name }));
    }
    try {
      await invoke("queue_add", { items });
      props.added(items.length);
      props.close();
    } catch (e) {
      props.fail(e);
    }
  };

  const Pick = (q: { label: string; value: string | undefined; list: Choice[]; on: (v: string) => void }): JSX.Element => (
    <label>{q.label}
      <select onChange={(e) => q.on(e.currentTarget.value)}>
        <For each={q.list}>{([v, l]) => <option value={v} selected={v === q.value}>{l}</option>}</For>
      </select>
    </label>
  );

  return (
    <form class="export-form" onSubmit={submit}>
      <h3>書き出し</h3>
      <div class="row">
        <label>保存した設定
          <select value={picked()} onChange={(e) => applyPreset(e.currentTarget.value)}>
            <option value="">選ばない</option>
            <For each={Object.keys(presets())}>{(n) => <option value={n} selected={n === picked()}>{n}</option>}</For>
          </select>
        </label>
        <Show when={picked()}><button type="button" onClick={removePreset}>この設定を削除</button></Show>
        <label>今の設定に名前を付ける
          <input type="text" value={presetName()} onInput={(e) => setPresetName(e.currentTarget.value)} onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); savePreset(); } }} />
        </label>
        <button type="button" disabled={!presetName().trim()} onClick={savePreset}>保存</button>
      </div>
      <fieldset>
        <legend>形式</legend>
        <div class="row">
          <label>種類
            <select name="format" onChange={(e) => set("format", e.currentTarget.value)}>
              <For each={GROUPS}>
                {([g, keys]) => <optgroup label={g}><For each={keys}>{(k) => <option value={k} selected={k === s.format}>{FORMATS[k].label}</option>}</For></optgroup>}
              </For>
            </select>
          </label>
          <Show when={def().codecs}>{(list) => <Pick label={s.format === "prores" || s.format === "dnxhr" ? "プロファイル" : "コーデック"} value={codec()} list={list()} on={(v) => set("codec", s.format, v)} />}</Show>
          <Show when={def().quality}>
            <Pick label="画質" value={s.quality === "bitrate" && !def().bitrate ? "high" : s.quality} list={def().bitrate ? [...QUALITY, ["bitrate", "ビットレートで指定"]] : QUALITY} on={(v) => set("quality", v)} />
          </Show>
          <Show when={def().bitrate && s.quality === "bitrate"}>
            <label>Mbps <input type="number" min="0.1" max="1000" step="0.1" required value={s.bitrate} onInput={(e) => set("bitrate", e.currentTarget.value)} /></label>
          </Show>
          <Show when={depths().length > 0}><Pick label="色深度" value={depth()} list={depths()} on={(v) => set("depth", s.format, v)} /></Show>
          <Show when={alphas().length > 0}><Pick label="透明(アルファ)" value={alpha()} list={alphas()} on={(v) => set("alpha", s.format, v)} /></Show>
          <Show when={s.format === "exr"}><Pick label="値" value={s.transfer} list={[["linear", "リニア"], ["srgb", "sRGB のまま"]]} on={(v) => set("transfer", v)} /></Show>
          <Show when={s.format === "gif"}><Pick label="色の減らし方" value={s.dither} list={[["diffusion", "なめらか"], ["ordered", "規則的な模様(小さい)"], ["none", "ぼかさない"]]} on={(v) => set("dither", v)} /></Show>
          <Show when={def().repeat}><Pick label="再生" value={s.repeat ? "1" : "0"} list={[["1", "繰り返す"], ["0", "1回だけ"]]} on={(v) => set("repeat", v === "1")} /></Show>
        </div>
        <p class="hint">{def().hint}</p>
      </fieldset>
      <div class="row">
        <label>範囲
          <select name="range" onChange={(e) => setRange(e.currentTarget.value)}>
            <option value="all" selected={range() === "all"}>全体(0〜{p().duration} f)</option>
            <Show when={p().loop}>{(l) => <option value="loop" selected={range() === "loop"}>ループ範囲({l().start}〜{l().end} f)</option>}</Show>
            <For each={p().markers ?? []}>{(m, i) => <option value={`m:${i()}`}>マーカー {m.name}({m.start}〜{markerEnd(i())} f)</option>}</For>
            <option value="custom">指定する</option>
            <Show when={def().sequence}><option value="still">今のフレームだけ(1枚の画像)</option></Show>
          </select>
        </label>
        <Show when={range() === "custom"}>
          <label>開始 <input type="number" min="0" max={p().duration - 1} value={custom.from} onInput={(e) => setCustom("from", e.currentTarget.value)} /></label>
          <label>終了 <input type="number" min="1" max={p().duration} value={custom.to} onInput={(e) => setCustom("to", e.currentTarget.value)} /></label>
        </Show>
        <Show when={draws() && !still()}><Pick label="フレームレート" value={s.fps} list={fpsChoices()} on={(v) => set("fps", v)} /></Show>
      </div>
      <Show when={draws()}>
        <fieldset>
          <legend>大きさ(複数選ぶと、その数だけキューに積む)</legend>
          <div class="sizes">
            <For each={sizes()}>
              {(x) => <label class="check"><input type="checkbox" checked={s.sizes.includes(x.key)} onChange={(e) => set("sizes", (l) => (e.currentTarget.checked ? [...l, x.key] : l.filter((k) => k !== x.key)))} /> {x.label} {x.w}×{x.h}</label>}
            </For>
          </div>
          <div class="row">
            <label>ほかの幅 <input type="number" min="16" value={s.cw} onInput={(e) => set("cw", e.currentTarget.value)} /></label>
            <label>ほかの高さ <input type="number" min="16" value={s.ch} onInput={(e) => set("ch", e.currentTarget.value)} /></label>
            <Show when={def().scale}>
              <label>縮小(%) <input type="number" min="5" max="100" value={s.scale} onInput={(e) => set("scale", e.currentTarget.value)} /></label>
            </Show>
          </div>
          <Show when={def().scale}><p class="hint">「縮小」は、選んだ大きさで描いてから縮めます。線の太さや文字の比率は変わりません。</p></Show>
        </fieldset>
        <div class="row">
          <Pick label="モーションブラー" value={s.samples} list={[["1", "なし"], ["4", "4サンプル"], ["8", "8サンプル"], ["16", "16サンプル"], ["32", "32サンプル"]]} on={(v) => set("samples", v)} />
          <Show when={s.samples !== "1"}>
            <label>シャッター角(度) <input type="number" min="1" max="360" value={s.shutter} onInput={(e) => set("shutter", e.currentTarget.value)} /></label>
          </Show>
        </div>
        <Show when={s.samples !== "1"}><p class="hint">mode: "pure" のスケッチだけにかかります。サンプル数の分だけ時間がかかります。</p></Show>
      </Show>
      <Show when={def().sound}>
        <Show when={!silent()} fallback={<p class="hint">この作品には音声がありません。</p>}>
          <div class="row">
            <Show when={!def().audioOnly}>
              <label class="check"><input type="checkbox" checked={s.audio} onChange={(e) => set("audio", e.currentTarget.checked)} /> 音声を入れる</label>
            </Show>
            <Show when={def().audioOnly || s.audio}>
              <Pick label="音量" value={s.lufs} list={[["0", "そのまま"], ["-14", "-14 LUFS(配信向け)"], ["-16", "-16 LUFS"], ["-23", "-23 LUFS(放送向け)"]]} on={(v) => set("lufs", v)} />
            </Show>
          </div>
          <Show when={def().audioOnly || s.audio}>
            <p class="hint">
              <Show when={loud()?.lufs != null && loud()} fallback="ミックスを測っています…">
                {(l) => `今のミックス全体: ${l().lufs!.toFixed(1)} LUFS、トゥルーピーク ${l().truePeakDb!.toFixed(1)} dBTP。合わせるときは、トゥルーピークを -1 dBTP に抑えます。`}
              </Show>
            </p>
          </Show>
        </Show>
      </Show>
      <Show when={draws() && !still()}>
        <label class="check"><input type="checkbox" checked={s.timing} onChange={(e) => set("timing", e.currentTarget.checked)} /> AE・Blender 用のタイミングデータも書き出す</label>
      </Show>
      <div class="actions">
        <button type="button" onClick={props.close}>やめる</button>
        <button type="submit" disabled={!!def().audioOnly && silent()}>{s.format === "timing" ? "書き出す" : "キューに追加"}</button>
      </div>
    </form>
  );
}

/** キューの項目の見出し(形式・種類・画質など、既定と違いが分かるもの) */
function describe(o: QueueItem["options"]): string {
  const f = FORMATS[o.format];
  const codec = f?.codecs?.find((c) => c[0] === o.codec)?.[1];
  return [
    f?.label ?? o.format.toUpperCase(),
    codec,
    f?.audioOnly ? null : o.width ? `${o.width}×${o.height}` : "作品の大きさ",
    o.scale ? `縮小 ${Math.round(o.scale * 100)}%` : null,
    o.still ? `${o.from} f の静止画` : null,
    o.fps ? `${o.fps} fps` : null,
    o.depth && o.depth > 8 ? `${o.depth}bit` : null,
    o.bitrate ? `${o.bitrate} Mbps` : o.quality ? `画質 ${QUALITY.find((q) => q[0] === o.quality)?.[1]}` : null,
    o.motionBlur ? `ブラー ${o.motionBlur.samples}` : null,
    o.timing ? "タイミングデータ付き" : null,
    o.name ? `(${o.name})` : null,
  ].filter(Boolean).join(" ");
}

export function QueueList(props: { items: QueueItem[]; progress: Record<string, number>; close: () => void; fail: (e: unknown) => void }) {
  const STATE = { waiting: "待機", running: "書き出し中", done: "完了", failed: "失敗", canceled: "中止" };
  const done = (it: QueueItem) => (it.state === "running" && it.job ? props.progress[it.job] ?? it.done : it.done);
  return (
    <div class="queue">
      <h3>レンダーキュー</h3>
      <Show when={props.items.length > 0} fallback={<p class="hint">キューは空です。「書き出し」から積むと、登録順に1つずつ書き出します。</p>}>
        <ul>
          <For each={props.items}>
            {(it) => (
              <li class={it.state}>
                <div class="meta">
                  <div>
                    <b>{it.options.work}</b> {describe(it.options)}
                  </div>
                  <div class="hint">
                    {STATE[it.state]}
                    <Show when={it.total > 0}> {done(it)} / {it.total} f</Show>
                    <Show when={it.elapsed > 0}> ・ {it.elapsed.toFixed(1)}秒</Show>
                    <Show when={it.loudness}>{(l) => ` ・ 音量 ${l().before.lufs.toFixed(1)} → ${l().after.lufs.toFixed(1)} LUFS(${l().after.truePeakDb.toFixed(1)} dBTP)`}</Show>
                    <Show when={it.error}> ・ {it.error}</Show>
                  </div>
                  <Show when={it.state === "running" && it.total > 0}>
                    <progress max={it.total} value={done(it)} />
                  </Show>
                </div>
                <Show when={it.state === "waiting" || it.state === "running"}>
                  <button onClick={() => invoke("queue_cancel", { id: it.id }).catch(props.fail)}>{it.state === "running" ? "止める" : "取り消す"}</button>
                </Show>
                <Show when={it.state === "done" && it.path}>
                  <button onClick={() => invoke("reveal", { path: it.path }).catch(props.fail)}>場所を開く</button>
                </Show>
              </li>
            )}
          </For>
        </ul>
      </Show>
      <div class="actions">
        <button onClick={() => invoke("queue_clear").catch(props.fail)}>終わったものを消す</button>
        <button onClick={props.close}>閉じる</button>
      </div>
    </div>
  );
}
