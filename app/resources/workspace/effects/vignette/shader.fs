/*{
  "DESCRIPTION": "周辺減光",
  "ISFVSN": "2",
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "amount", "TYPE": "float", "DEFAULT": 0.5, "MIN": 0.0, "MAX": 1.0 },
    { "NAME": "softness", "TYPE": "float", "DEFAULT": 0.5, "MIN": 0.01, "MAX": 1.0 }
  ]
}*/

void main() {
  vec4 c = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord);
  vec2 p = (isf_FragNormCoord - 0.5) * vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  float v = smoothstep(0.9, 0.9 - softness, length(p));
  gl_FragColor = vec4(c.rgb * mix(1.0, v, amount), c.a);
}
