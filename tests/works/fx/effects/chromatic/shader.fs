/*{
  "DESCRIPTION": "色収差(赤・緑・青を中心へ向けて少しずつ違う大きさで読む)",
  "ISFVSN": "2",
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "amount", "TYPE": "float", "DEFAULT": 4.0, "MIN": 0.0, "MAX": 40.0 }
  ]
}*/

// 読む位置はいつも中心の側へずらす(画像の外を読まないので、端に色の筋が出ない)
void main() {
  vec2 uv = isf_FragNormCoord;
  vec2 d = (uv - 0.5) * amount / RENDERSIZE * 2.0;
  vec4 r = IMG_NORM_PIXEL(inputImage, uv);
  vec4 g = IMG_NORM_PIXEL(inputImage, uv - d);
  vec4 b = IMG_NORM_PIXEL(inputImage, uv - 2.0 * d);
  gl_FragColor = vec4(r.r, g.g, b.b, max(g.a, max(r.a, b.a)));
}
