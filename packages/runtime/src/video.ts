// 動画素材。Rustコアが WebCodecs で読める形(元のファイルかプロキシ)を用意し、Mediabunny でフレームを取り出す。
// frameAt(t) は t 秒の「フレーム番号」で決まる1枚を返すので、シークしても書き出しても同じ絵になる。
// 順に進むとき(再生・書き出し)は前から続けて取り出し、キーフレームからの読み直しを避ける。
import { withRealTimers } from "./clock.js";

export interface VideoInfo {
  file: string;
  proxy: boolean;
  codec: string;
  alpha: boolean;
  width: number;
  height: number;
  fps: [number, number];
  duration: number | null;
}

type Frame = HTMLCanvasElement | OffscreenCanvas;

export class VideoClip {
  readonly fps: number;
  /** フレーム数(長さ × fps) */
  readonly frames: number;
  private next = -1;
  private iter: AsyncGenerator<{ canvas: Frame } | null> | null = null;
  private last: { index: number; canvas: Frame | null } | null = null;

  constructor(readonly info: VideoInfo, private sink: any, private first: number) {
    this.fps = info.fps[0] / info.fps[1];
    this.frames = Math.max(1, Math.round((info.duration ?? 0) * this.fps));
  }

  get width() {
    return this.info.width;
  }
  get height() {
    return this.info.height;
  }
  get duration() {
    return this.frames / this.fps;
  }

  /** t 秒(動画の先頭からの時刻)のフレーム番号。範囲の外は端のフレーム */
  indexAt(t: number): number {
    return Math.min(this.frames - 1, Math.max(0, Math.floor(t * this.fps + 1e-6)));
  }

  /** t 秒のフレーム。drawImage にそのまま渡せる(次に frameAt を呼ぶまで使える) */
  async frameAt(t: number): Promise<Frame | null> {
    const index = this.indexAt(t);
    if (this.last?.index === index) return this.last.canvas;
    const canvas = await withRealTimers(async () => {
      // 続きのフレームなら続けて取り出す。飛んだら取り出しをやり直す
      if (!this.iter || index !== this.next) {
        await this.iter?.return(null);
        const self = this;
        // 動画の終わりまでの有限の列にする(Mediabunny は時刻の列を先読みして配列に積むので、無限だと止まらない)
        function* stamps() {
          for (let i = index; i < self.frames; i++) yield self.first + (i + 0.5) / self.fps;
        }
        this.iter = this.sink.canvasesAtTimestamps(stamps());
      }
      const r = await this.iter!.next();
      this.next = index + 1;
      return r.done ? null : r.value?.canvas ?? null;
    });
    this.last = { index, canvas };
    return canvas;
  }

  async dispose() {
    await this.iter?.return(null);
  }
}

/** 作品の assets/ の動画を開く */
export async function loadVideo(work: string, rel: string): Promise<VideoClip> {
  const r = await fetch(`/work/${encodeURIComponent(work)}/video/assets/${rel}`);
  if (!r.ok) throw new Error(`assets/${rel} を動画として読めない: ${await r.text()}`);
  const info = (await r.json()) as VideoInfo;
  return withRealTimers(async () => {
    const mb: any = await import("mediabunny");
    const input = new mb.Input({ source: new mb.UrlSource(`/work/${encodeURIComponent(work)}/files/${info.file}`), formats: mb.ALL_FORMATS });
    const track = await input.getPrimaryVideoTrack();
    if (!track) throw new Error(`assets/${rel} に映像のトラックがない`);
    if (!(await track.canDecode())) throw new Error(`assets/${rel} をこの環境でデコードできない(${info.codec})`);
    const first = await track.getFirstTimestamp();
    const sink = new mb.CanvasSink(track, { alpha: info.alpha, poolSize: 2 });
    return new VideoClip(info, sink, first);
  });
}
