/*{
  "DESCRIPTION": "残像(前のフレームの結果を薄めて下に重ねる。ずらす・回すと流れる)",
  "ISFVSN": "2",
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "decay", "TYPE": "float", "DEFAULT": 0.85, "MIN": 0.0, "MAX": 0.99 },
    { "NAME": "zoom", "TYPE": "float", "DEFAULT": 1.0, "MIN": 0.9, "MAX": 1.1 },
    { "NAME": "rotate", "TYPE": "float", "DEFAULT": 0.0, "MIN": -5.0, "MAX": 5.0 }
  ],
  "PASSES": [
    { "TARGET": "accum", "PERSISTENT": true, "FLOAT": true },
    {}
  ]
}*/

// accum にはプリマルチプライドで溜める(入力と出力はストレートアルファ)
void main() {
  vec2 uv = isf_FragNormCoord;
  if (PASSINDEX == 0) {
    float a = radians(rotate);
    vec2 q = mat2(cos(a), -sin(a), sin(a), cos(a)) * (uv - 0.5) / zoom + 0.5;
    vec4 prev = (q.x < 0.0 || q.y < 0.0 || q.x > 1.0 || q.y > 1.0) ? vec4(0.0) : IMG_NORM_PIXEL(accum, q);
    vec4 cur = IMG_NORM_PIXEL(inputImage, uv);
    vec4 c = vec4(cur.rgb * cur.a, cur.a);
    gl_FragColor = c + prev * decay * (1.0 - cur.a);
  } else {
    vec4 o = IMG_NORM_PIXEL(accum, uv);
    gl_FragColor = vec4(o.a > 0.0 ? o.rgb / o.a : vec3(0.0), o.a);
  }
}
