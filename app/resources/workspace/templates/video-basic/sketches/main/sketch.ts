import { defineSketch, type VideoClip } from "@sketchbench/runtime";

// 動画素材を画面に合わせて置く。assets/ に動画を置き、file にその名前を入れる(ProRes などはアプリが読める形に変換してから使う)
export default defineSketch({
  mode: "pure",
  renderer: "canvas2d",
  params: {
    file: { type: "text", default: "clip.mp4" },
    fit: { type: "enum", options: ["contain", "cover"], default: "contain" },
  },
  async setup({ assets, p }) {
    try {
      return { clip: (await assets.video(p.file)) as VideoClip | null, error: "" };
    } catch (e) {
      return { clip: null, error: String(e) };
    }
  },
  async draw({ g, t, width, height, p }, s) {
    g.clearRect(0, 0, width, height);
    if (!s.clip) {
      g.fillStyle = "#8b8f98";
      g.font = "24px sans-serif";
      g.fillText(`assets/${p.file} を置いてください`, 40, 60);
      return;
    }
    const frame = await s.clip.frameAt(t);
    if (!frame) return;
    const k = p.fit === "cover" ? Math.max(width / s.clip.width, height / s.clip.height) : Math.min(width / s.clip.width, height / s.clip.height);
    const w = s.clip.width * k, h = s.clip.height * k;
    g.drawImage(frame, (width - w) / 2, (height - h) / 2, w, h);
  },
});
