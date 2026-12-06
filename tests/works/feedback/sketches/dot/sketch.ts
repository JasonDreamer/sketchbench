import { defineSketch } from "@sketchbench/runtime";

// 透明の背景に動く点を描く。残像はエフェクト(effects/trails)で付ける
export default defineSketch({
  mode: "pure",
  renderer: "canvas2d",
  params: {},
  draw({ g, t, width, height }) {
    g.clearRect(0, 0, width, height);
    for (let i = 0; i < 3; i++) {
      const a = t * (1.5 + i * 0.7) + i * 2.1;
      g.fillStyle = ["#ff5a7a", "#ffd25a", "#5ad2ff"][i];
      g.beginPath();
      g.arc(width / 2 + Math.cos(a) * (60 + i * 30), height / 2 + Math.sin(a * 1.3) * (50 + i * 15), 10, 0, Math.PI * 2);
      g.fill();
    }
  },
});
