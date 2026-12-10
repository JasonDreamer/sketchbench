// assets.vocal() が返す歌。歌声合成のファイルの歌詞・母音・音の高さを作品時刻 t(秒)で引く。
// 前のフレームの状態を持たない(純粋スケッチのまま使える)。ファイルの読み込みと整理は Rust コア(vocal.rs)が行う。

export interface VocalNote { lyric: string; raw: string; phoneme: string; vowel: string; slur: boolean; pitch: number; start: number; end: number; phrase: number }
interface TrackData { name: string; notes: VocalNote[]; pitch: [number, number][] }
interface SongData { name: string; duration: number; tempos: [number, number][]; tracks: TrackData[] }

/** 1音(伸ばす音符は前の音に含める) */
export interface Syllable { lyric: string; vowel: string; pitch: number; start: number; end: number; index: number; phrase: number }
export interface Phrase { text: string; start: number; end: number; index: number; syllables: Syllable[] }
type Active<T> = T & { elapsed: number; progress: number; after: number };

/** この秒数より長くあいた点の間は、補間せずに前の値を保つ */
const MAX_LERP = 0.05;

function lastLE<T>(a: T[], t: number, key: (x: T) => number): number {
  let lo = 0, hi = a.length - 1, r = -1;
  while (lo <= hi) {
    const m = (lo + hi) >> 1;
    if (key(a[m]) <= t) { r = m; lo = m + 1; } else hi = m - 1;
  }
  return r;
}

const byStart = (x: { start: number }) => x.start;

/** 時刻 t に有効なもの(終わったあとも tail 秒は返す) */
function active<T extends { start: number; end: number }>(list: T[], t: number, tail: number): Active<T> | null {
  const x = list[lastLE(list, t, byStart)];
  if (!x || t >= x.end + tail) return null;
  return { ...x, elapsed: t - x.start, progress: Math.min(1, (t - x.start) / Math.max(1e-9, x.end - x.start)), after: Math.max(0, t - x.end) };
}

export class VocalTrack {
  readonly name: string;
  readonly trackNames: string[];
  readonly duration: number;
  readonly tempos: [number, number][];
  readonly notes: VocalNote[];
  readonly syllables: Syllable[] = [];
  readonly phrases: Phrase[] = [];
  private curve: [number, number][];

  constructor(d: SongData, track: number | string | undefined, offset: number) {
    const data = typeof track === "string" ? d.tracks.find((x) => x.name === track) : d.tracks[track ?? 0];
    this.trackNames = d.tracks.map((x) => x.name);
    if (!data) throw new Error(`歌 ${JSON.stringify(track ?? 0)} がない(あるのは ${this.trackNames.map((n, k) => `${k}: ${n}`).join("、") || "なし"})`);
    this.name = data.name;
    this.duration = d.duration;
    this.tempos = d.tempos.map(([t, b]) => [t + offset, b]);
    this.notes = data.notes.map((n) => ({ ...n, start: n.start + offset, end: n.end + offset }));
    this.curve = data.pitch.map(([t, v]) => [t + offset, v]);
    for (const n of this.notes) {
      const last = this.syllables[this.syllables.length - 1];
      if (n.slur && last) {
        last.end = n.end;
        last.lyric += n.lyric;
      } else this.syllables.push({ lyric: n.lyric, vowel: n.vowel, pitch: n.pitch, start: n.start, end: n.end, index: this.syllables.length, phrase: n.phrase });
    }
    for (const s of this.syllables) {
      const p = (this.phrases[s.phrase] ??= { text: "", start: s.start, end: s.end, index: s.phrase, syllables: [] });
      // ローマ字や英単語どうしの間には空白を入れる(クリップにするときの vocal.rs と同じ)
      p.text += (/[a-z0-9]$/i.test(p.text) && /^[a-z0-9]/i.test(s.lyric) ? " " : "") + s.lyric;
      p.end = s.end;
      p.syllables.push(s);
    }
  }

  /** 鳴っている音符(伸ばす音符もそのまま) */
  noteAt(t: number): Active<VocalNote> | null {
    return active(this.notes, t, 0);
  }

  /** 歌っている1音。tail 秒だけ、終わったあとも返す */
  syllableAt(t: number, tail = 0): Active<Syllable> | null {
    return active(this.syllables, t, tail);
  }

  /** 歌っているフレーズ。tail 秒だけ、終わったあとも返す */
  phraseAt(t: number, tail = 0): Active<Phrase> | null {
    return active(this.phrases, t, tail);
  }

  /** 直前に歌い始めた音からの秒数(なければ Infinity) */
  since(t: number): number {
    const s = this.syllables[lastLE(this.syllables, t, byStart)];
    return s ? t - s.start : Infinity;
  }

  /** 音の高さ(ノート番号、小数)。ビブラートなどを含む。歌っていなければ null */
  pitchAt(t: number): number | null {
    const n = this.notes[lastLE(this.notes, t, byStart)];
    if (!n || t >= n.end) return null;
    const i = lastLE(this.curve, t, (p) => p[0]);
    // この音符に入ってからの点がなければ、音符の高さのまま
    if (i < 0 || this.curve[i][0] < n.start - MAX_LERP) return n.pitch;
    const a = this.curve[i], b = this.curve[i + 1];
    if (!b || b[0] - a[0] > MAX_LERP || b[0] <= a[0]) return a[1];
    return a[1] + ((b[1] - a[1]) * (t - a[0])) / (b[0] - a[0]);
  }
}

export async function loadVocal(work: string, rel: string, opts: { offset?: number; track?: number | string; gap?: number }): Promise<VocalTrack> {
  const r = await fetch(`/work/${encodeURIComponent(work)}/vocal/assets/${rel}${opts.gap != null ? `?gap=${opts.gap}` : ""}`);
  if (!r.ok) throw new Error(await r.text());
  return new VocalTrack(await r.json(), opts.track, opts.offset ?? 0);
}
