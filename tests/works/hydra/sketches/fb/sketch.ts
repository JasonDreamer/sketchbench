import { defineSketch } from "@sketchbench/runtime";

// 前のフレームを読む式。o1 は o0 の前のフレームを読み、o1 を表示する。luma で暗い所を透明にする
export default defineSketch({
  mode: "pure",
  renderer: "hydra",
  params: {},
  setup({ g }) {
    const { shape, src, o0, o1, render } = g;
    shape(4, 0.15, 0.01).scrollX(({ time }) => Math.sin(time * 2) * 0.3).color(1, 0.4, 0.2).add(src(o0).scale(1.02).rotate(0.02), 0.93).out(o0);
    src(o0).luma(0.1, 0.05).out(o1);
    render(o1);
  },
  draw() {},
});
