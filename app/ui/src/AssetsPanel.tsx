// アセットのエディタ。作品の assets/ の一覧(種類・大きさ・使っている場所)、ウィンドウへのドロップで assets/ に写す、
// 音声は解析の結果(BPM・ビートの数)を見て音声トラックに入れる・外す、MIDI はノートの範囲を見る、
// 歌声合成のファイルは歌詞をクリップにする、イベント対応表(eventMap)を編集する。
import { createResource, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { ProjectLike } from "./timeline-model";

type Asset = { rel: string; kind: string; size: number; usedBy: string[] };
const SB = "http://sb.localhost";
const KIND: Record<string, string> = { audio: "音声", midi: "MIDI", vocal: "歌声合成", image: "画像", font: "フォント", video: "動画", data: "データ", other: "その他" };

const size = (n: number) => (n >= 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);

/** 歌詞を入れられるクリップトラック(App の clipTracks) */
type ClipTarget = { layer: string; track: string; decl: { fields: Record<string, string> } };
type VocalSummary = { name: string; notes: unknown[]; text: string }[];

export function AssetsPanel(props: { work: string; project: ProjectLike; tracks: ClipTarget[]; edit: (op: Record<string, unknown>) => Promise<any>; status: (s: string) => void; fail: (e: unknown) => void }) {
  const [assets, { refetch }] = createResource(async () => (await invoke<{ assets: Asset[] }>("assets_list")).assets);
  const [info, setInfo] = createSignal<Record<string, string>>({});
  const [dropping, setDropping] = createSignal(false);

  /** 音声の解析(なければここで作られる)と、MIDIのノートの範囲を1行にまとめる */
  const describe = async (a: Asset) => {
    if (info()[a.rel]) return;
    setInfo((m) => ({ ...m, [a.rel]: "読んでいます…" }));
    try {
      if (a.kind === "audio") {
        const r = await (await fetch(`${SB}/work/${encodeURIComponent(props.work)}/analysis/${a.rel}`)).json();
        setInfo((m) => ({ ...m, [a.rel]: `${r.duration.toFixed(1)}秒 ・ BPM ${r.bpm ? r.bpm.toFixed(1) : "不明"} ・ ビート ${r.beats.length} ・ オンセット ${r.onsets.length}` }));
      } else if (a.kind === "midi") {
        const r = await (await fetch(`${SB}/work/${encodeURIComponent(props.work)}/midi/${a.rel}`)).json();
        const pitches = (r.notes ?? []).map((n: any) => n.pitch);
        const last = Math.max(0, ...(r.notes ?? []).map((n: any) => n.end));
        setInfo((m) => ({ ...m, [a.rel]: pitches.length ? `ノート ${pitches.length} ・ 音の高さ ${Math.min(...pitches)}〜${Math.max(...pitches)} ・ ${last.toFixed(1)}秒まで` : "ノートなし" }));
      } else if (a.kind === "vocal") {
        const ts = await loadVocal(a.rel);
        setInfo((m) => ({ ...m, [a.rel]: ts.map((t) => `${t.name || "歌"}: ${t.notes.length}音「${t.text.slice(0, 24)}${t.text.length > 24 ? "…" : ""}」`).join(" ・ ") || "歌詞がない" }));
      } else setInfo((m) => ({ ...m, [a.rel]: "" }));
    } catch (e) {
      setInfo((m) => ({ ...m, [a.rel]: `読めない: ${e}` }));
    }
  };

  const loadVocal = async (rel: string): Promise<VocalSummary> => {
    const r = await fetch(`${SB}/work/${encodeURIComponent(props.work)}/vocal/${rel}`);
    if (!r.ok) throw new Error(await r.text());
    const d = await r.json();
    return d.tracks.map((t: any) => ({ name: t.name, notes: t.notes, text: t.notes.map((n: any) => n.lyric).join("") }));
  };
  // 歌詞をクリップにする設定を開いているファイルと、その中の歌
  const [vocal, setVocal] = createSignal<{ rel: string; songs: VocalSummary } | null>(null);
  const textTracks = () => props.tracks.filter((t) => Object.values(t.decl.fields ?? {}).includes("text"));
  const openVocal = async (rel: string) => {
    if (vocal()?.rel === rel) return setVocal(null);
    try {
      setVocal({ rel, songs: await loadVocal(rel) });
    } catch (e) {
      props.fail(e);
    }
  };
  const importVocal = async (ev: SubmitEvent) => {
    ev.preventDefault();
    const fd = new FormData(ev.currentTarget as HTMLFormElement);
    const [layer, track] = String(fd.get("target")).split("|");
    try {
      const r = await invoke<{ added: string[] }>("import_vocal", {
        options: {
          path: vocal()!.rel, layer, track, unit: fd.get("unit"), vocalTrack: Number(fd.get("song") ?? 0),
          offset: Number(fd.get("offset")) || 0, gap: Number(fd.get("gap")) || undefined, replace: !!fd.get("replace"),
        },
      });
      props.status(`歌詞を ${r.added.length} 個のクリップにした(${layer} ${track})`);
      setVocal(null);
    } catch (e) {
      props.fail(e);
    }
  };
  /** 音声トラックの位置(秒)。歌は曲と同じ位置から始まることが多いので、既定にする */
  const audioStart = () => Number((((audio()[0]?.offset ?? 0) * props.project.fps[1]) / props.project.fps[0]).toFixed(3));

  const audio = () => ((props.project as any).audio ?? []) as { asset: string; offset?: number; gain?: number }[];
  const inAudio = (rel: string) => audio().some((x) => x.asset === rel);
  const toggleAudio = (rel: string) =>
    props.edit({ op: "setAudio", audio: inAudio(rel) ? audio().filter((x) => x.asset !== rel) : [...audio(), { asset: rel, offset: 0 }] }).then(refetch);

  // イベント対応表: { 名前: { midi, note?, channel? } | { times } }
  const eventMap = () => ((props.project as any).eventMap ?? {}) as Record<string, any>;
  const setEvent = (name: string, v: any | null, rename?: string) => {
    const m = { ...eventMap() };
    delete m[name];
    if (v) m[rename ?? name] = v;
    return props.edit({ op: "setEventMap", eventMap: m }).then(refetch);
  };
  const addEvent = (midi?: string) => {
    let n = 1;
    while (eventMap()[`event${n}`]) n++;
    return setEvent(`event${n}`, midi ? { midi } : { times: [] });
  };

  onMount(async () => {
    // ファイルをウィンドウにドロップしたら assets/ に写す
    const un = await getCurrentWebview().onDragDropEvent(async (e) => {
      const p = e.payload as { type: string; paths?: string[] };
      if (p.type === "enter" || p.type === "over") setDropping(true);
      else if (p.type === "leave") setDropping(false);
      else if (p.type === "drop") {
        setDropping(false);
        if (!p.paths?.length) return;
        try {
          const r = await invoke<{ imported: string[] }>("assets_import", { paths: p.paths });
          props.status(`assets/ に写した: ${r.imported.join(", ")}`);
          refetch();
        } catch (err) {
          props.fail(err);
        }
      }
    });
    onCleanup(un);
  });

  return (
    <div class={`assets pane${dropping() ? " dropping" : ""}`}>
      <p class="hint">ファイルをウィンドウにドロップすると、作品の assets/ に写します。</p>
      <Show when={(assets() ?? []).length > 0} fallback={<p class="hint">素材はまだありません。</p>}>
        <ul class="asset-list">
          <For each={assets()}>
            {(a) => (
              <li>
                <div class="meta" onMouseEnter={() => describe(a)}>
                  <div><b>{a.rel.replace(/^assets\//, "")}</b> <span class="hint">{KIND[a.kind] ?? a.kind} ・ {size(a.size)}</span></div>
                  <div class="hint">{info()[a.rel] ?? ""}{a.usedBy.length ? ` ・ 使用: ${a.usedBy.join(", ")}` : ""}</div>
                </div>
                <Show when={a.kind === "audio"}>
                  <button onClick={() => toggleAudio(a.rel)}>{inAudio(a.rel) ? "音声トラックから外す" : "音声トラックに入れる"}</button>
                </Show>
                <Show when={a.kind === "midi"}>
                  <button onClick={() => addEvent(a.rel)} title="このMIDIのノートを名前つきのイベントにする">イベントに使う</button>
                </Show>
                <Show when={a.kind === "vocal"}>
                  <button onClick={() => openVocal(a.rel)} aria-expanded={vocal()?.rel === a.rel}>歌詞をクリップにする</button>
                </Show>
                <Show when={vocal()?.rel === a.rel && vocal()}>
                  {(v) => (
                    <Show when={textTracks().length > 0} fallback={<p class="hint vocal-form">歌詞を入れるクリップトラックがありません。スケッチに tracks を宣言してください(例: tracks: {"{ words: { fields: { text: \"text\" } } }"})。</p>}>
                      <form class="vocal-form" onSubmit={importVocal}>
                        <Show when={v().songs.length > 1}>
                          <label>歌
                            <select name="song"><For each={v().songs}>{(t, i) => <option value={i()}>{t.name || `歌 ${i() + 1}`}({t.notes.length}音)</option>}</For></select>
                          </label>
                        </Show>
                        <label>入れる先
                          <select name="target"><For each={textTracks()}>{(t) => <option value={`${t.layer}|${t.track}`}>{t.layer} {t.track}</option>}</For></select>
                        </label>
                        <label>分け方
                          <select name="unit"><option value="syllable">1音ずつ</option><option value="phrase">フレーズごと</option></select>
                        </label>
                        <label>フレーズを分ける間(秒) <input type="number" name="gap" min="0.01" step="0.01" value="0.3" /></label>
                        <label>歌の先頭の位置(秒) <input type="number" name="offset" step="0.001" value={audioStart()} /></label>
                        <label class="check"><input type="checkbox" name="replace" checked /> 今のクリップを消してから入れる</label>
                        <button type="submit">クリップにする</button>
                      </form>
                    </Show>
                  )}
                </Show>
              </li>
            )}
          </For>
        </ul>
      </Show>
      <h3>イベント対応表</h3>
      <p class="hint">スケッチは events.since("名前", t) などで引きます。ノートの番号を変えてもスケッチは書き換えずに済みます。</p>
      <table class="events">
        <tbody>
          <For each={Object.entries(eventMap())}>
            {([name, v]) => (
              <tr>
                <td><input value={name} aria-label="イベントの名前" onChange={(e) => e.currentTarget.value && e.currentTarget.value !== name && setEvent(name, v, e.currentTarget.value)} /></td>
                <Show when={typeof v.midi === "string"} fallback={
                  <td colSpan={3}><input value={(v.times ?? []).join(", ")} aria-label="時刻(秒、カンマ区切り)" placeholder="時刻(秒、カンマ区切り)"
                    onChange={(e) => setEvent(name, { times: e.currentTarget.value.split(",").map((x) => Number(x.trim())).filter((x) => Number.isFinite(x)) })} /></td>
                }>
                  <td>
                    <select aria-label="MIDIファイル" onChange={(e) => setEvent(name, { ...v, midi: e.currentTarget.value })}>
                      <For each={(assets() ?? []).filter((a) => a.kind === "midi")}>{(a) => <option value={a.rel} selected={a.rel === v.midi}>{a.rel.replace(/^assets\//, "")}</option>}</For>
                    </select>
                  </td>
                  <td><input type="number" min="0" max="127" value={v.note ?? ""} placeholder="ノート(全部)" aria-label="ノート番号"
                    onChange={(e) => setEvent(name, { ...v, note: e.currentTarget.value === "" ? undefined : Number(e.currentTarget.value) })} /></td>
                  <td><input type="number" min="0" max="15" value={v.channel ?? ""} placeholder="ch(全部)" aria-label="チャンネル"
                    onChange={(e) => setEvent(name, { ...v, channel: e.currentTarget.value === "" ? undefined : Number(e.currentTarget.value) })} /></td>
                </Show>
                <td><button onClick={() => setEvent(name, null)} aria-label={`${name} を消す`}>消す</button></td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
      <div class="actions" style={{ "justify-content": "flex-start" }}>
        <button onClick={() => addEvent()}>時刻で決めるイベントを足す</button>
      </div>
    </div>
  );
}
