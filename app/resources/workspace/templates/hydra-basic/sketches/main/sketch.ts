import { defineSketch } from "@sketchbench/runtime";

// Hydra の式は setup で1回だけ組み、フレームごとに変わる値は () => 値 の関数で渡す。
// src(o0) で前のフレームを読むと、シークのときはアプリが保存点から描き直す。
export default defineSketch({
  mode: "pure",
  renderer: "hydra",
  params: {
    frequency: { type: "float", default: 18, min: 1, max: 60 },
    feedback: { type: "float", default: 0.6, min: 0, max: 0.95 },
  },
  setup({ g, p }) {
    const { osc, noise, src, o0 } = g;
    const v = { ...p };
    osc(() => v.frequency, 0.08, 1.2)
      .modulate(noise(2.5, 0.15), 0.2)
      .kaleid(5)
      .blend(src(o0).scale(1.01), () => v.feedback)
      .out(o0);
    return v;
  },
  draw({ p }, v) {
    Object.assign(v, p); // 式の中の関数が読む値を、このフレームの params にする
  },
});
