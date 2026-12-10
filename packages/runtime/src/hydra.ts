// Hydra(hydra-synth)レンダラー。自分のループと音声入力は使わず、時刻 t を外から渡して1フレームずつ描く。
// hydra-synth は AGPL なので、アプリのコードには混ぜず、配布用バンドルを別のスクリプトとして読み込む(グローバルの Hydra)。
//
// src(o0) や prev() は前のフレームの出力(o0〜o3 がそれぞれ持つ2枚のバッファ)を読む。これを使う式かどうかを setup のあとに調べ、
// 使うなら feedback を出して、ISF の PERSISTENT と同じ保存点の仕組みに載せる。使わなければどの順で描いても同じ絵になる。

import type { FeedbackProg, PersistentSnap } from "./isf.js";
import type { FrameInfo, Renderer } from "./renderers.js";

let bundle: Promise<any> | null = null;

function loadBundle(): Promise<any> {
  bundle ??= new Promise((resolve, reject) => {
    const s = document.createElement("script");
    s.src = "/vendor/hydra-synth.js";
    s.onload = () => {
      const H = (globalThis as any).Hydra;
      const C = H?.default ?? H;
      if (typeof C === "function") resolve(C);
      else reject(new Error("hydra-synth を読み込んだが Hydra がない"));
    };
    s.onerror = () => reject(new Error("hydra-synth を読み込めない"));
    document.head.appendChild(s);
  });
  return bundle;
}

/** Hydra は描画中のエラーを console に出して続けるので、その間だけ横取りして最初の1つを返す */
function catchErrors(fn: () => void): unknown {
  const { log, warn } = console;
  let err: unknown = null;
  const tap = (orig: (...a: unknown[]) => void) => (...a: unknown[]) => {
    const e = a.find((x) => x instanceof Error);
    if (e) err ??= e;
    else orig.apply(console, a);
  };
  console.log = tap(log);
  console.warn = tap(warn);
  try {
    fn();
  } finally {
    console.log = log;
    console.warn = warn;
  }
  return err;
}

/** 出力(o0〜o3)のバッファの保存と復元。使っている出力だけを扱う */
class HydraBuffers implements FeedbackProg {
  readonly used = new Set<any>();
  constructor(private hydra: any) {}

  snapshot(): PersistentSnap {
    const out: PersistentSnap = [];
    for (const o of this.used) {
      // [今の結果, その前の結果] の順
      for (const k of [0, 1]) {
        const fbo = o.fbos[k === 0 ? o.pingPongIndex : 1 - o.pingPongIndex];
        const data = new Uint8Array(fbo.width * fbo.height * 4);
        this.hydra.regl.read({ framebuffer: fbo, data });
        out.push({ name: `${o.label}.${k}`, w: fbo.width, h: fbo.height, data });
      }
    }
    return out;
  }

  restore(snap: PersistentSnap) {
    this.reset();
    for (const s of snap) {
      const [label, k] = s.name.split(".");
      const o = this.hydra.o.find((x: any) => x.label === label);
      if (o) o.fbos[Number(k)].color[0].subimage({ width: s.w, height: s.h, data: s.data });
    }
  }

  reset() {
    for (const o of this.hydra.o) {
      o.pingPongIndex = 0;
      for (const fbo of o.fbos) this.hydra.regl.clear({ framebuffer: fbo, color: [0, 0, 0, 0] });
    }
  }
}

export async function createHydra(w: number, h: number, sequential: boolean): Promise<Renderer> {
  const Hydra = await loadBundle();
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  // 先に作っておくと、Hydra の中の regl も同じコンテキストを使う(描いたあとの canvas を合成で読むので内容を残す)
  const gl = canvas.getContext("webgl", { alpha: true, premultipliedAlpha: true, preserveDrawingBuffer: true, antialias: false });
  if (!gl) throw new Error("WebGL を使えない");
  const hydra = new Hydra({ canvas, width: w, height: h, autoLoop: false, makeGlobal: false, detectAudio: false, enableStreamCapture: false, precision: "highp" });
  // Hydra が配列に足すメソッド([1,2].fast() など)を、ほかのスケッチの for..in に出さない
  for (const n of ["fast", "smooth", "ease", "offset", "fit"]) if (n in Array.prototype) Object.defineProperty(Array.prototype, n, { enumerable: false });
  const g = hydra.synth;
  // マウスは書き出しで再現できないので、動かない値にする
  g.mouse = { x: 0, y: 0 };

  const buffers = new HydraBuffers(hydra);
  let feedback = false;
  let locked = false;
  for (const o of hydra.o) {
    const render = o.render;
    o.render = (passes: any[]) => {
      if (locked) throw new Error("out() は setup で呼ぶ(draw で呼ぶなら mode を sequential にする)。フレームごとに変えたい値は、引数に () => 値 の関数で渡す");
      render.call(o, passes);
      buffers.used.add(o);
      // prevBuffer は宣言だけで1回出る。prev() を使う式では本文にも出る
      if (passes[0].frag.split("prevBuffer").length > 2) feedback = true;
    };
    const getTexture = o.getTexture;
    o.getTexture = () => {
      feedback = true;
      return getTexture.call(o);
    };
  }
  // もとの out はシェーダーの組み立ての失敗を console に出すだけなので、例外のまま返す
  hydra.generator.sourceClass.prototype.out = function (this: any, output?: any) {
    const o = output ?? this.defaultOutput;
    o.render(this.glsl(o));
  };

  const tick = (t: number, fps: number) => {
    const dt = 1000 / fps;
    const speed = Number(g.speed) || 0;
    // tick は time に dt を足してから描くので、足した結果が t になるようにしておく
    g.time = t * speed - dt * 0.001 * speed;
    return catchErrors(() => hydra.tick(dt));
  };

  return {
    kind: "hydra", canvas, g,
    get feedback() {
      return feedback ? buffers : null;
    },
    ready() {
      // 式の中でほかの出力を読むかは描いてみないと分からないので、1回空描きして調べてから、バッファを空に戻す
      tick(0, 30);
      buffers.reset();
      locked = !sequential;
    },
    async frame(draw, info: FrameInfo) {
      await draw();
      const err = tick(info.t, info.fps);
      if (err) throw err;
    },
    dispose() {
      hydra.regl.destroy();
      gl.getExtension("WEBGL_lose_context")?.loseContext();
    },
  };
}
