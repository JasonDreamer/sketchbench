// レンダラー: スケッチの g(描画コンテキスト)と canvas を用意する。
// canvas2d / webgl / p5 / shader(ISF)/ hydra(hydra.ts)/ html(html.ts)。three は後のフェーズ。

import { advanceTo, now } from "./clock.js";
import { createHtml } from "./html.js";
import { createHydra } from "./hydra.js";
import { deepen } from "./precision.js";
import { IsfProgram, type FeedbackProg } from "./isf.js";

/** 描くフレームの時刻(自分で時刻を進めるレンダラーに渡す) */
export interface FrameInfo {
  /** レイヤー時刻(秒) */
  t: number;
  fps: number;
}

export interface Renderer {
  kind: string;
  canvas: HTMLCanvasElement;
  g: any;
  /** 1フレーム描く。drawはスケッチのdraw(gを使う) */
  frame(draw: () => unknown, info: FrameInfo): Promise<void>;
  /** setup が終わったあとに1回 */
  ready?(): void;
  /** 前のフレームの結果を使っているなら、その保存と復元(使っていなければ null) */
  readonly feedback?: FeedbackProg | null;
  dispose(): void;
}

function makeCanvas(w: number, h: number): HTMLCanvasElement {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  return c;
}

export async function createRenderer(kind: string, w: number, h: number, host: HTMLElement, mode: string): Promise<Renderer> {
  switch (kind) {
    case "canvas2d": {
      const canvas = makeCanvas(w, h);
      const g = canvas.getContext("2d", { alpha: true })!;
      return { kind, canvas, g, async frame(draw) { await draw(); }, dispose() {} };
    }
    case "webgl": {
      const canvas = makeCanvas(w, h);
      const g = canvas.getContext("webgl2", { preserveDrawingBuffer: true, premultipliedAlpha: true, antialias: true })!;
      deepen(g);
      return {
        kind, canvas, g,
        async frame(draw) { await draw(); },
        dispose() { g.getExtension("WEBGL_lose_context")?.loseContext(); },
      };
    }
    case "p5":
      return createP5(w, h, host);
    case "hydra":
      return createHydra(w, h, mode === "sequential");
    case "html":
      return createHtml(w, h);
    default:
      throw new Error(`未対応のrenderer: ${kind}(使えるのは canvas2d・webgl・p5・hydra・html)`);
  }
}

/** p5はインスタンスモードで作り、noLoop() と redraw() で1フレームずつ駆動する。 */
async function createP5(w: number, h: number, host: HTMLElement): Promise<Renderer> {
  const mod: any = await import("p5");
  const P5 = mod.default ?? mod;
  const holder = document.createElement("div");
  holder.style.display = "none";
  host.appendChild(holder);
  let current: (() => unknown) | null = null;
  let ready = false;
  const inst = new P5((p: any) => {
    p.setup = () => {
      p.pixelDensity(1);
      p.createCanvas(w, h);
      p.noLoop();
      ready = true;
    };
    p.draw = () => current?.();
  }, holder);
  // p5の初期化は仮想時計のrAFやタイマーを使うことがあるので、時刻を止めたまま流す
  for (let i = 0; i < 500 && !ready; i++) {
    advanceTo(now());
    await new Promise((r) => queueMicrotask(() => r(null)));
    if (!ready) await Promise.resolve();
  }
  if (!ready) throw new Error("p5の setup が終わらない");
  const canvas: HTMLCanvasElement = inst.canvas ?? holder.querySelector("canvas");
  return {
    kind: "p5", canvas, g: inst,
    async frame(draw) {
      let err: unknown = null;
      current = () => {
        try {
          return draw();
        } catch (e) {
          err = e;
        }
      };
      await inst.redraw();
      current = null;
      if (err) throw err;
    },
    dispose() {
      inst.remove();
      holder.remove();
    },
  };
}

// ---------------------------------------------------------------- ISF(シェーダーモード)
// 実行は isf.ts の IsfProgram(画像入力と複数パスに対応)。PERSISTENT のバッファがあれば前のフレームに依存する

export { isfInputs, hexToRgba, type IsfInput } from "./isf.js";

export function createIsf(source: string, meta: any, w: number, h: number): Renderer & { persistent: boolean; prog: IsfProgram; setUniforms(v: Record<string, any>, time: number, delta: number, frame: number, inputs?: { layer(id: string): HTMLCanvasElement | null }): void } {
  const canvas = makeCanvas(w, h);
  const gl = canvas.getContext("webgl2", { preserveDrawingBuffer: true, premultipliedAlpha: false })!;
  deepen(gl);
  const prog = new IsfProgram(gl, source, meta);
  let state = { values: {} as Record<string, any>, time: 0, delta: 0, frame: 0, images: {} as Record<string, HTMLCanvasElement | null> };
  const imageNames = prog.inputs.filter((i) => i.type === "image").map((i) => i.name);
  return {
    kind: "shader", canvas, g: gl, persistent: prog.persistent, prog, feedback: prog.persistent ? prog : null,
    setUniforms(values, time, delta, frame, inputs) {
      const images: Record<string, HTMLCanvasElement | null> = {};
      for (const n of imageNames) images[n] = inputs?.layer(n) ?? null;
      state = { values, time, delta, frame, images };
    },
    async frame(draw) {
      await draw(); // 入力の値を受け取る
      prog.render({ width: w, height: h, values: state.values, images: state.images, time: state.time, delta: state.delta, frame: state.frame, out: null });
    },
    dispose() {
      prog.dispose();
      gl.getExtension("WEBGL_lose_context")?.loseContext();
    },
  };
}
