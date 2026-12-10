import { defineSketch } from "@sketchbench/runtime";

// ほかのレイヤーの絵を s0 に入れて加工する
export default defineSketch({
  mode: "pure",
  renderer: "hydra",
  params: {},
  setup({ g }) {
    g.src(g.s0).pixelate(24, 14).invert().out();
  },
  draw({ g, inputs }) {
    const c = inputs.layer("bg");
    if (c && g.s0.src !== c) g.s0.init({ src: c });
  },
});
