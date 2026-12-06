/*{
  "DESCRIPTION": "前のフレームを少し広げて薄め、動く点を足す(シェーダー自身のフィードバック)",
  "ISFVSN": "2",
  "INPUTS": [
    { "NAME": "decay", "TYPE": "float", "DEFAULT": 0.94, "MIN": 0.0, "MAX": 0.99 }
  ],
  "PASSES": [
    { "TARGET": "buf", "PERSISTENT": true, "FLOAT": true },
    {}
  ]
}*/

void main() {
  vec2 uv = isf_FragNormCoord;
  if (PASSINDEX == 0) {
    vec2 q = (uv - 0.5) * 0.985 + 0.5;
    vec4 prev = IMG_NORM_PIXEL(buf, q) * decay;
    vec2 p = vec2(0.5 + 0.3 * cos(TIME * 2.0), 0.5 + 0.3 * sin(TIME * 3.0));
    float d = length((uv - p) * RENDERSIZE / RENDERSIZE.y);
    float s = smoothstep(0.03, 0.0, d);
    gl_FragColor = max(prev, vec4(vec3(0.2, 0.6, 1.0) * s, s));
  } else {
    vec4 o = IMG_NORM_PIXEL(buf, uv);
    gl_FragColor = vec4(o.a > 0.0 ? o.rgb / o.a : vec3(0.0), o.a);
  }
}
