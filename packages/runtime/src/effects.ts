// エフェクトチェーン。レイヤーの描画結果に ISF のフィルタ(inputImage を受けるシェーダー)を順にかける。
// 合成器と同じ WebGL コンテキストで動かし、結果をテクスチャのまま合成器へ渡す(別のコンテキストの canvas を写すと、
// 最初の1回だけ前の内容が写ることがあり、描く順番で結果が変わった)。
// ISF は左下が原点でストレートアルファ、合成器は上の行から並ぶプリマルチプライドアルファなので、最後に上下を返してアルファを掛ける。
import { isDeep } from "./precision.js";
import { IsfProgram, isfInputs, type GlImage } from "./isf.js";

/** ISF の入力型を params の型へ(キーフレームの補間に使う) */
export const ISF_PARAM_TYPES: Record<string, string> = { float: "float", long: "int", bool: "bool", event: "bool", point2d: "vec2", color: "rgba" };

export interface FxStep {
  prog: IsfProgram;
  values: Record<string, any>;
}

const VS = `#version 300 es
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`;
// 上下を返し、アルファを掛ける(合成器の形へ)
const FS_OUT = `#version 300 es
precision highp float;
uniform sampler2D uTex;
uniform vec2 uSize;
out vec4 o;
void main() {
  vec4 c = texture(uTex, vec2(gl_FragCoord.x, uSize.y - gl_FragCoord.y) / uSize);
  o = vec4(c.rgb * c.a, c.a);
}`;

export class FxRunner {
  private programs = new Map<string, IsfProgram>();
  private buf: { tex: WebGLTexture; fb: WebGLFramebuffer; w: number; h: number }[] = [];
  private outProg: WebGLProgram;
  private outFb: WebGLFramebuffer;

  constructor(readonly gl: WebGL2RenderingContext) {
    const sh = (type: number, src: string) => {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(`エフェクトの出力シェーダー: ${gl.getShaderInfoLog(s)}`);
      return s;
    };
    const p = gl.createProgram()!;
    gl.attachShader(p, sh(gl.VERTEX_SHADER, VS));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FS_OUT));
    gl.linkProgram(p);
    this.outProg = p;
    this.outFb = gl.createFramebuffer()!;
  }

  /**
   * エフェクトのシェーダーを読んで用意する。owner(レイヤーとチェーンの何番目か)ごとに別に持つ
   * (PERSISTENT のバッファは前のフレームの結果を持つので、同じシェーダーでもレイヤーごとに分ける)
   */
  async program(url: string, owner: string): Promise<{ prog: IsfProgram; types: Record<string, string>; defaults: Record<string, any> }> {
    const key = `${owner}|${url}`;
    let prog = this.programs.get(key);
    if (!prog) {
      const r = await fetch(url);
      const body = await r.json();
      if (!r.ok || !body.ok) throw new Error((body?.diagnostics ?? []).map((d: any) => d.message).join("\n") || `${url} を読めない`);
      prog = new IsfProgram(this.gl, body.source, body.meta);
      if (!prog.inputs.some((i) => i.type === "image" && i.name === "inputImage")) throw new Error(`${url}: エフェクトには image 型の inputImage が要る`);
      (prog as any).meta = body.meta;
      this.programs.set(key, prog);
    }
    const types: Record<string, string> = {};
    const defaults: Record<string, any> = {};
    for (const i of isfInputs((prog as any).meta)) {
      if (i.type === "image") continue;
      types[i.name] = ISF_PARAM_TYPES[i.type] ?? "float";
      defaults[i.name] = i.default;
    }
    return { prog, types, defaults };
  }

  private newTex(w: number, h: number) {
    const gl = this.gl;
    const tex = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    if (isDeep()) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, w, h, 0, gl.RGBA, gl.HALF_FLOAT, null);
    else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    return tex;
  }

  private target(i: number, w: number, h: number) {
    const gl = this.gl;
    const b = this.buf[i];
    if (b && b.w === w && b.h === h) return b;
    if (b) gl.deleteTexture(b.tex);
    const tex = this.newTex(w, h);
    const fb = gl.createFramebuffer()!;
    gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    this.buf[i] = { tex, fb, w, h };
    return this.buf[i];
  }

  /**
   * input(レイヤーの canvas)に steps を順にかけ、結果を新しいテクスチャで返す(合成器の向きとアルファの形)。
   * 返したテクスチャは呼んだ側が持つ(キャッシュに入れるか、合成のあとで消す)
   */
  run(input: TexImageSource, w: number, h: number, steps: FxStep[], time: number, delta: number, frame: number): WebGLTexture {
    const gl = this.gl;
    if (!steps.length) throw new Error("エフェクトがない");
    let src: TexImageSource | GlImage = input;
    let last!: WebGLTexture;
    steps.forEach((s, k) => {
      const dst = this.target(k % 2, w, h);
      s.prog.render({ width: w, height: h, values: s.values, images: { inputImage: src }, time, delta, frame, out: dst.fb });
      src = { tex: dst.tex, w, h };
      last = dst.tex;
    });
    const out = this.newTex(w, h);
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.outFb);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, out, 0);
    gl.viewport(0, 0, w, h);
    gl.useProgram(this.outProg);
    gl.disable(gl.BLEND);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, last);
    gl.uniform1i(gl.getUniformLocation(this.outProg, "uTex"), 0);
    gl.uniform2f(gl.getUniformLocation(this.outProg, "uSize"), w, h);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, null, 0);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    return out;
  }
}
