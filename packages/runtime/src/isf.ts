// ISF(Interactive Shader Format)の実行。シェーダーモードのスケッチ(shader.fs)とエフェクト(フィルタ)の両方で使う。
// 対応するもの: float・bool・long・event・color・point2D・image の入力、複数パス(PASSES の TARGET・WIDTH・HEIGHT・FLOAT・PERSISTENT)、
// IMG_PIXEL・IMG_NORM_PIXEL・IMG_THIS_PIXEL・IMG_THIS_NORM_PIXEL・IMG_SIZE。audio・audioFFT の入力と IMPORTED はまだ。
// 座標は GL と同じく左下が原点。画像の入力は上下を返して上げ、左下原点で読めるようにする。

import { isDeep, uploadSource } from "./precision.js";

export interface IsfInput { name: string; type: string; default?: any; min?: any; max?: any }

/** isfクレートが出したメタデータの入力を、名前と型だけの形にそろえる */
export function isfInputs(meta: any): IsfInput[] {
  const raw: any[] = meta?.inputs ?? meta?.INPUTS ?? [];
  return raw.map((i) => {
    const name = i.NAME ?? i.name;
    const type = String(i.TYPE ?? i.type ?? i.ty ?? "float").toLowerCase();
    const inner = typeof i.ty === "object" ? (Object.values(i.ty)[0] as any) : i;
    return { name, type: typeof i.ty === "object" ? Object.keys(i.ty)[0].toLowerCase() : type, default: inner?.DEFAULT ?? inner?.default, min: inner?.MIN ?? inner?.min, max: inner?.MAX ?? inner?.max };
  });
}

interface PassDecl { target?: string; persistent: boolean; float: boolean; width?: string; height?: string }

function isfPasses(meta: any): PassDecl[] {
  const raw: any[] = meta?.passes ?? meta?.PASSES ?? [];
  return raw.map((p) => ({
    target: p.TARGET ?? p.target ?? undefined,
    persistent: !!(p.PERSISTENT ?? p.persistent),
    float: !!(p.FLOAT ?? p.float),
    width: p.WIDTH ?? p.width ?? undefined,
    height: p.HEIGHT ?? p.height ?? undefined,
  }));
}

const GLSL_TYPE: Record<string, string> = { float: "float", bool: "bool", event: "bool", long: "int", color: "vec4", point2d: "vec2", image: "sampler2D" };

const VERT = `#version 300 es
out vec2 isf_FragNormCoord;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  isf_FragNormCoord = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`;

/** WIDTH・HEIGHT の式("$WIDTH/2.0"、"floor($HEIGHT*0.5)" など)を数にする */
function evalSize(expr: string | undefined, vars: Record<string, number>, fallback: number): number {
  if (!expr) return fallback;
  const e = String(expr).replace(/\$(\w+)/g, (_, n) => String(vars[n] ?? 0));
  if (!/^[\d\s.+\-*/(),a-z]*$/i.test(e)) return fallback;
  try {
    const f = new Function("floor", "ceil", "round", "max", "min", "pow", "sqrt", "abs", `return (${e});`);
    const v = Number(f(Math.floor, Math.ceil, Math.round, Math.max, Math.min, Math.pow, Math.sqrt, Math.abs));
    return Number.isFinite(v) && v >= 1 ? Math.round(v) : fallback;
  } catch {
    return fallback;
  }
}

/** 同じ WebGL コンテキストのテクスチャを画像の入力として渡すとき */
export interface GlImage { tex: WebGLTexture; w: number; h: number }
const isGlImage = (x: unknown): x is GlImage => !!x && typeof x === "object" && "tex" in (x as object) && (x as any).tex instanceof WebGLTexture;

/** PERSISTENT のバッファの中身(フィードバックの保存点)。float のバッファは Float32Array */
export type PersistentSnap = { name: string; w: number; h: number; data: Uint8Array | Float32Array }[];

interface Target { name: string; persistent: boolean; float: boolean; w: number; h: number; tex: WebGLTexture[]; fb: WebGLFramebuffer[]; cur: number }

/** 前のフレームの結果を持つもの。engine.ts が保存点を取って、シークのときに戻す */
export interface FeedbackProg {
  snapshot(): PersistentSnap;
  restore(snap: PersistentSnap): void;
  reset(): void;
}

// 浮動小数の canvas へ書くときも、8bit のときと同じ範囲に揃える(アルファは0〜1、負の値とNaNは0)。1を超える色は残す
const DEEP_MAIN = `
#undef main
uniform int SB_CLAMP;
void main() {
  sb_main();
  if (SB_CLAMP == 1) {
    vec4 c = mix(sb_FragColor, vec4(0.0), isnan(sb_FragColor));
    sb_FragColor = vec4(clamp(c.rgb, 0.0, 65504.0), clamp(c.a, 0.0, 1.0));
  }
}`;

export class IsfProgram implements FeedbackProg {
  readonly inputs: IsfInput[];
  readonly passes: PassDecl[];
  /** PERSISTENT のバッファがある(前のフレームの結果を使う) */
  readonly persistent: boolean;
  private prog: WebGLProgram;
  private targets = new Map<string, Target>();
  private imageTex = new Map<string, WebGLTexture>();
  private loc = new Map<string, WebGLUniformLocation | null>();
  private floatOk: boolean;

  constructor(private gl: WebGL2RenderingContext, source: string, meta: any) {
    this.inputs = isfInputs(meta);
    this.passes = isfPasses(meta);
    if (this.passes.length === 0) this.passes = [{ persistent: false, float: false }];
    this.persistent = this.passes.some((p) => p.persistent);
    this.floatOk = !!gl.getExtension("EXT_color_buffer_float");
    const unsupported = this.inputs.filter((i) => !GLSL_TYPE[i.type]).map((i) => `${i.name}(${i.type})`);
    if (unsupported.length) throw new Error(`この入力型にはまだ対応していない: ${unsupported.join(", ")}`);
    const images = [...this.inputs.filter((i) => i.type === "image").map((i) => i.name), ...this.passes.filter((p) => p.target).map((p) => p.target!)];
    // IMG_* は名前ごとに書き換える(WebGL の GLSL ES 3.00 ではマクロのトークン連結 ## が使えない)
    const names = [...new Set(images)];
    const body = source
      .replace(/^\s*\/\*[\s\S]*?\*\//, "")
      .replace(/IMG_SIZE\(\s*(\w+)\s*\)/g, "_$1_imgSize")
      .replace(/IMG_THIS_NORM_PIXEL\(\s*(\w+)\s*\)/g, "texture($1, isf_FragNormCoord)")
      .replace(/IMG_THIS_PIXEL\(\s*(\w+)\s*\)/g, "texture($1, isf_FragNormCoord)")
      .replace(/IMG_NORM_PIXEL\(\s*(\w+)\s*,/g, "texture($1,")
      .replace(/IMG_PIXEL\(\s*(\w+)\s*,/g, "_isf_px_$1(");
    const frag = `#version 300 es
precision highp float;
precision highp int;
uniform float TIME;
uniform float TIMEDELTA;
uniform int FRAMEINDEX;
uniform int PASSINDEX;
uniform vec2 RENDERSIZE;
uniform vec4 DATE;
${this.inputs.filter((i) => i.type !== "image").map((i) => `uniform ${GLSL_TYPE[i.type]} ${i.name};`).join("\n")}
${names.map((n) => `uniform sampler2D ${n};\nuniform vec2 _${n}_imgSize;\nvec4 _isf_px_${n}(vec2 c) { return texture(${n}, c / _${n}_imgSize); }`).join("\n")}
in vec2 isf_FragNormCoord;
out vec4 sb_FragColor;
#define gl_FragColor sb_FragColor
#define texture2D texture
${isDeep() ? `#define main sb_main\n${body}\n${DEEP_MAIN}` : body}`;
    const sh = (type: number, src: string) => {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error("GLSLのコンパイルエラー:\n" + gl.getShaderInfoLog(s));
      return s;
    };
    const prog = gl.createProgram()!;
    gl.attachShader(prog, sh(gl.VERTEX_SHADER, VERT));
    gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, frag));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error("GLSLのリンクエラー:\n" + gl.getProgramInfoLog(prog));
    this.prog = prog;
  }

  private u(name: string) {
    if (!this.loc.has(name)) this.loc.set(name, this.gl.getUniformLocation(this.prog, name));
    return this.loc.get(name)!;
  }

  private newTex(w: number, h: number, float: boolean): WebGLTexture {
    const gl = this.gl;
    const t = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    if (float && this.floatOk) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, w, h, 0, gl.RGBA, gl.HALF_FLOAT, null);
    else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    return t;
  }

  /** パスの書き込み先(大きさが変わったら作り直す。PERSISTENT は読み書きを入れ替える2枚) */
  private target(p: PassDecl, w: number, h: number): Target {
    const gl = this.gl;
    let t = this.targets.get(p.target!);
    if (t && t.w === w && t.h === h) return t;
    if (t) for (const x of t.tex) gl.deleteTexture(x);
    const n = p.persistent ? 2 : 1;
    const tex = Array.from({ length: n }, () => this.newTex(w, h, p.float));
    const fb = tex.map((x) => {
      const f = gl.createFramebuffer()!;
      gl.bindFramebuffer(gl.FRAMEBUFFER, f);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, x, 0);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      return f;
    });
    t = { name: p.target!, persistent: p.persistent, float: p.float, w, h, tex, fb, cur: 0 };
    this.targets.set(p.target!, t);
    return t;
  }

  /** PERSISTENT のバッファを空にする(先頭からやり直すとき) */
  reset() {
    const gl = this.gl;
    for (const t of this.targets.values()) {
      for (const f of t.fb) {
        gl.bindFramebuffer(gl.FRAMEBUFFER, f);
        gl.clearColor(0, 0, 0, 0);
        gl.clear(gl.COLOR_BUFFER_BIT);
      }
    }
  }

  /** PERSISTENT のバッファの今の中身を読み出す(フィードバックの保存点) */
  snapshot(): PersistentSnap {
    const gl = this.gl;
    const out: PersistentSnap = [];
    for (const t of this.targets.values()) {
      if (!t.persistent) continue;
      const float = t.float && this.floatOk;
      const data = float ? new Float32Array(t.w * t.h * 4) : new Uint8Array(t.w * t.h * 4);
      gl.bindFramebuffer(gl.FRAMEBUFFER, t.fb[t.cur]);
      gl.readPixels(0, 0, t.w, t.h, gl.RGBA, float ? gl.FLOAT : gl.UNSIGNED_BYTE, data);
      out.push({ name: t.name, w: t.w, h: t.h, data });
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    return out;
  }

  /** snapshot() の中身に戻す(空なら全部空にする)。大きさが変わっていたバッファは空のまま */
  restore(snap: PersistentSnap) {
    const gl = this.gl;
    this.reset();
    for (const s of snap) {
      const p = this.passes.find((x) => x.target === s.name);
      if (!p) continue;
      const t = this.target(p, s.w, s.h);
      t.cur = 0;
      gl.bindTexture(gl.TEXTURE_2D, t.tex[0]);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, s.w, s.h, gl.RGBA, s.data instanceof Float32Array ? gl.FLOAT : gl.UNSIGNED_BYTE, s.data);
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  }

  /**
   * 全パスを描く。最後のパス(TARGET なし)は out(null なら既定のフレームバッファ)へ。
   * images は image 入力に渡す canvas など(上下を返して上げる)
   */
  render(o: { width: number; height: number; values: Record<string, any>; images?: Record<string, TexImageSource | GlImage | null>; time: number; delta: number; frame: number; out: WebGLFramebuffer | null }) {
    const gl = this.gl;
    gl.useProgram(this.prog);
    gl.disable(gl.BLEND);
    let unit = 0;
    const bindImage = (name: string, tex: WebGLTexture | null, w: number, h: number) => {
      const l = this.u(name);
      if (l == null) return;
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.uniform1i(l, unit);
      gl.uniform2f(this.u(`_${name}_imgSize`), w, h);
      unit++;
    };
    // 数値などの入力
    gl.uniform1f(this.u("TIME"), o.time);
    gl.uniform1f(this.u("TIMEDELTA"), o.delta);
    gl.uniform1i(this.u("FRAMEINDEX"), o.frame);
    gl.uniform2f(this.u("RENDERSIZE"), o.width, o.height);
    for (const i of this.inputs) {
      if (i.type === "image") continue;
      const v = o.values[i.name] ?? i.default;
      const l = this.u(i.name);
      if (l == null || v == null) continue;
      switch (i.type) {
        case "float": gl.uniform1f(l, Number(v)); break;
        case "long": gl.uniform1i(l, Number(v) | 0); break;
        case "bool": case "event": gl.uniform1i(l, v ? 1 : 0); break;
        case "point2d": gl.uniform2f(l, v[0], v[1]); break;
        case "color": {
          const c = typeof v === "string" ? hexToRgba(v) : v;
          gl.uniform4f(l, c[0], c[1], c[2], c[3] ?? 1);
          break;
        }
      }
    }
    // 画像の入力(毎フレーム上げ直す)
    const images: [string, WebGLTexture | null, number, number][] = [];
    for (const i of this.inputs.filter((x) => x.type === "image")) {
      const src = o.images?.[i.name] ?? null;
      let tex = this.imageTex.get(i.name) ?? null;
      if (!tex) {
        tex = this.newTex(1, 1, false);
        this.imageTex.set(i.name, tex);
      }
      let w = 1, h = 1;
      if (src && isGlImage(src)) {
        // 同じコンテキストのテクスチャ(エフェクトの途中の結果。左下が原点なのでそのまま)
        images.push([i.name, src.tex, src.w, src.h]);
        continue;
      }
      if (src) {
        gl.bindTexture(gl.TEXTURE_2D, tex);
        gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
        gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
        uploadSource(gl, src as TexImageSource);
        gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
        w = (src as any).width ?? (src as any).displayWidth ?? 1;
        h = (src as any).height ?? (src as any).displayHeight ?? 1;
      }
      images.push([i.name, tex, w, h]);
    }
    const vars: Record<string, number> = { WIDTH: o.width, HEIGHT: o.height };
    for (const i of this.inputs) if (typeof o.values[i.name] === "number") vars[i.name] = o.values[i.name];
    this.passes.forEach((p, k) => {
      let w = o.width, h = o.height, fb: WebGLFramebuffer | null = o.out;
      let writing: Target | null = null;
      // 書き込み先を先に用意する(作るときにテクスチャを結ぶので、画像を結んだあとだと結び先を上書きしてしまう)
      if (p.target) {
        w = evalSize(p.width, vars, o.width);
        h = evalSize(p.height, vars, o.height);
        writing = this.target(p, w, h);
      }
      unit = 0;
      for (const [n, t, iw, ih] of images) bindImage(n, t, iw, ih);
      gl.uniform1i(this.u("PASSINDEX"), k);
      gl.uniform1i(this.u("SB_CLAMP"), writing?.float ? 0 : 1);
      // 名前付きのバッファを読めるようにする(PERSISTENT は今の内容を読み、もう一方に書く)。
      // PERSISTENT でないバッファは、自分に書くパスの間は結ばない(読み書きが同じだとフィードバックループになる)
      for (const t of this.targets.values()) bindImage(t.name, writing === t && !t.persistent ? null : t.tex[t.cur], t.w, t.h);
      if (writing) {
        const dst = writing.persistent ? 1 - writing.cur : 0;
        fb = writing.fb[dst];
        gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
        gl.viewport(0, 0, w, h);
        gl.uniform2f(this.u("RENDERSIZE"), w, h);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        writing.cur = dst;
      } else {
        gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
        gl.viewport(0, 0, o.width, o.height);
        gl.uniform2f(this.u("RENDERSIZE"), o.width, o.height);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      }
    });
    // 最後のパスが TARGET を持つときは、その内容を出力へ写す(ISF の決まり: 最後のパスの結果が出力)
    const last = this.passes[this.passes.length - 1];
    if (last.target) {
      const t = this.targets.get(last.target)!;
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, t.fb[t.cur]);
      gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, o.out);
      gl.blitFramebuffer(0, 0, t.w, t.h, 0, 0, o.width, o.height, gl.COLOR_BUFFER_BIT, gl.LINEAR);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    }
  }

  dispose() {
    const gl = this.gl;
    for (const t of this.targets.values()) for (const x of t.tex) gl.deleteTexture(x);
    for (const x of this.imageTex.values()) gl.deleteTexture(x);
    gl.deleteProgram(this.prog);
  }
}

export function hexToRgba(hex: string): number[] {
  const m = hex.replace("#", "");
  const n = m.length === 3 ? m.split("").map((c) => c + c).join("") : m;
  return [0, 2, 4, 6].map((i) => (i < n.length ? parseInt(n.slice(i, i + 2), 16) / 255 : 1));
}
