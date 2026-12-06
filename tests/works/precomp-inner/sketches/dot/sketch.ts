import { defineSketch } from "@sketchbench/runtime";

// 透明の背景に、回る点と枠を描く(プリコンポーズの回帰テスト用。大きさとfpsを外の作品と変えてある)
export default defineSketch({
  mode: "pure",
  renderer: "canvas2d",
  params: {
    color: { type: "color", default: "#ff7a59" },
  },
  draw({ g, t, frame, width, height, p }) {
    g.clearRect(0, 0, width, height);
    g.strokeStyle = "rgba(255,255,255,0.8)";
    g.lineWidth = 6;
    g.strokeRect(3, 3, width - 6, height - 6);
    const a = t * Math.PI;
    g.fillStyle = p.color;
    g.beginPath();
    g.arc(width / 2 + Math.cos(a) * 60, height / 2 + Math.sin(a) * 60, 24, 0, Math.PI * 2);
    g.fill();
    // フレーム番号を棒の長さで出す(内側の作品のフレームで描けているか見る)
    g.fillStyle = "rgba(120,200,255,0.9)";
    g.fillRect(10, height - 22, (frame % 96) * 1.8, 10);
  },
});
