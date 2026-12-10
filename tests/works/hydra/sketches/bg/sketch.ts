import { defineSketch } from "@sketchbench/runtime";

// 前のフレームを読まない式(どの順で描いても同じ)。関数と配列の引数も使う
export default defineSketch({
  mode: "pure",
  renderer: "hydra",
  params: { freq: { type: "float", default: 12 } },
  setup({ g, p }) {
    const v = { freq: p.freq };
    g.osc(() => v.freq, 0.1, 1).rotate([0, 0.5, 1].smooth(), 0.1).brightness(() => Math.random() * 0.05).out();
    return v;
  },
  draw({ p }, v) {
    v.freq = p.freq;
  },
});
