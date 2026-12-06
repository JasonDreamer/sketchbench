/*{
  "DESCRIPTION": "ぼかし(縦横に分けたガウスぼかし)",
  "ISFVSN": "2",
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "radius", "TYPE": "float", "DEFAULT": 8.0, "MIN": 0.0, "MAX": 64.0 }
  ],
  "PASSES": [ { "TARGET": "horizontal" }, {} ]
}*/

vec4 blur(sampler2D img, vec2 size, vec2 dir) {
  vec2 uv = isf_FragNormCoord;
  float sigma = max(radius, 0.001) / 2.0;
  vec4 sum = vec4(0.0);
  float wsum = 0.0;
  for (int i = -24; i <= 24; i++) {
    float x = float(i) * radius / 24.0;
    float w = exp(-0.5 * x * x / (sigma * sigma));
    vec4 c = texture(img, uv + dir * x / size);
    sum += vec4(c.rgb * c.a, c.a) * w;
    wsum += w;
  }
  sum /= wsum;
  return sum.a > 0.0 ? vec4(sum.rgb / sum.a, sum.a) : vec4(0.0);
}

void main() {
  if (PASSINDEX == 0) gl_FragColor = blur(inputImage, IMG_SIZE(inputImage), vec2(1.0, 0.0));
  else gl_FragColor = blur(horizontal, IMG_SIZE(horizontal), vec2(0.0, 1.0));
}
