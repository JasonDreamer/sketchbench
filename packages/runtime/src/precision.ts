// レイヤーの canvas の精度。ふだん(プレビューと8bitの書き出し)は8bit、16bit以上で書き出すときは16bit浮動小数にする。
// 浮動小数にすると、階調が細かくなるだけでなく、1を超える明るさも合成器まで届く(EXR に残せる)。

let deep = false;

/** 書き出しの最初に、canvas を作る前に1回だけ決める */
export function setDeep(on: boolean) {
  deep = on;
}

export function isDeep() {
  return deep;
}

/** WebGL2 の canvas を16bit浮動小数にする(deep でないときと、GPU が対応していないときは何もしない) */
export function deepen(gl: WebGL2RenderingContext) {
  if (!deep || !gl.getExtension("EXT_color_buffer_float")) return;
  (gl as any).drawingBufferStorage(gl.RGBA16F, gl.drawingBufferWidth, gl.drawingBufferHeight);
}

/** canvas や動画のフレームを、結んであるテクスチャに上げる。8bit で上げると浮動小数の canvas も8bitに丸まる */
export function uploadSource(gl: WebGL2RenderingContext, source: TexImageSource) {
  if (deep) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, gl.RGBA, gl.HALF_FLOAT, source);
  else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
}
