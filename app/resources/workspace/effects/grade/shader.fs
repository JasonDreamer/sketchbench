/*{
  "DESCRIPTION": "色調整(露出・コントラスト・彩度・色かぶり)",
  "ISFVSN": "2",
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "exposure", "TYPE": "float", "DEFAULT": 0.0, "MIN": -4.0, "MAX": 4.0 },
    { "NAME": "contrast", "TYPE": "float", "DEFAULT": 1.0, "MIN": 0.0, "MAX": 3.0 },
    { "NAME": "saturation", "TYPE": "float", "DEFAULT": 1.0, "MIN": 0.0, "MAX": 3.0 },
    { "NAME": "tint", "TYPE": "color", "DEFAULT": [1.0, 1.0, 1.0, 1.0] }
  ]
}*/

void main() {
  vec4 c = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord);
  vec3 rgb = c.rgb * exp2(exposure);
  rgb = (rgb - 0.5) * contrast + 0.5;
  float l = dot(rgb, vec3(0.2126, 0.7152, 0.0722));
  rgb = mix(vec3(l), rgb, saturation) * tint.rgb;
  gl_FragColor = vec4(clamp(rgb, 0.0, 1.0), c.a);
}
