/*{
  "DESCRIPTION": "フィルムグレイン(フレーム番号で決まる粒。同じフレームは同じ粒)",
  "ISFVSN": "2",
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "amount", "TYPE": "float", "DEFAULT": 0.08, "MIN": 0.0, "MAX": 0.5 },
    { "NAME": "size", "TYPE": "float", "DEFAULT": 1.5, "MIN": 1.0, "MAX": 8.0 }
  ]
}*/

float hash(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

void main() {
  vec4 c = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord);
  vec2 cell = floor(gl_FragCoord.xy / size);
  float n = hash(cell + float(FRAMEINDEX) * 17.13) - 0.5;
  gl_FragColor = vec4(clamp(c.rgb + n * amount, 0.0, 1.0), c.a);
}
