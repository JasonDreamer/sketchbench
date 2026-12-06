/*{
  "DESCRIPTION": "ブルーム(明るい所をぼかして足す)",
  "ISFVSN": "2",
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "threshold", "TYPE": "float", "DEFAULT": 0.6, "MIN": 0.0, "MAX": 1.0 },
    { "NAME": "radius", "TYPE": "float", "DEFAULT": 16.0, "MIN": 0.0, "MAX": 64.0 },
    { "NAME": "intensity", "TYPE": "float", "DEFAULT": 1.0, "MIN": 0.0, "MAX": 4.0 }
  ],
  "PASSES": [
    { "TARGET": "bright", "WIDTH": "floor($WIDTH/2.0)", "HEIGHT": "floor($HEIGHT/2.0)" },
    { "TARGET": "blurX", "WIDTH": "floor($WIDTH/2.0)", "HEIGHT": "floor($HEIGHT/2.0)" },
    { "TARGET": "blurY", "WIDTH": "floor($WIDTH/2.0)", "HEIGHT": "floor($HEIGHT/2.0)" },
    {}
  ]
}*/

vec4 blur(sampler2D img, vec2 size, vec2 dir) {
  vec2 uv = isf_FragNormCoord;
  float r = max(radius, 0.001) / 2.0;
  float sigma = r / 2.0;
  vec4 sum = vec4(0.0);
  float wsum = 0.0;
  for (int i = -16; i <= 16; i++) {
    float x = float(i) * r / 16.0;
    float w = exp(-0.5 * x * x / (sigma * sigma));
    sum += texture(img, uv + dir * x / size) * w;
    wsum += w;
  }
  return sum / wsum;
}

void main() {
  if (PASSINDEX == 0) {
    vec4 c = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord);
    float l = dot(c.rgb, vec3(0.2126, 0.7152, 0.0722));
    gl_FragColor = vec4(c.rgb * c.a * smoothstep(threshold, threshold + 0.1, l), 1.0);
  } else if (PASSINDEX == 1) {
    gl_FragColor = blur(bright, IMG_SIZE(bright), vec2(1.0, 0.0));
  } else if (PASSINDEX == 2) {
    gl_FragColor = blur(blurX, IMG_SIZE(blurX), vec2(0.0, 1.0));
  } else {
    vec4 c = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord);
    vec3 glow = IMG_NORM_PIXEL(blurY, isf_FragNormCoord).rgb * intensity;
    float a = clamp(max(c.a, max(glow.r, max(glow.g, glow.b))), 0.0, 1.0);
    vec3 rgb = c.rgb * c.a + glow;
    gl_FragColor = vec4(a > 0.0 ? rgb / a : vec3(0.0), a);
  }
}
