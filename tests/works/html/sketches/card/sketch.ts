import { defineSketch } from "@sketchbench/runtime";

// 透明の背景に、文字組み・影・CSS アニメーション(終わるもの・繰り返すもの)・疑似要素・縦書き・SVG を置く
const tile = "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="8" height="8" fill="#ffd25a"/></svg>');

export default defineSketch({
  mode: "pure",
  renderer: "html",
  params: {},
  setup({ g }) {
    g.innerHTML = `
      <style>
        .win { position: absolute; left: 40px; top: 40px; width: 220px; background: #c0c0c0; border: 2px outset #fff; box-shadow: 8px 8px 12px rgba(0,0,0,.4); font: 14px "Yu Gothic UI", sans-serif; }
        .win::before { content: "ウィンドウ"; display: block; background: linear-gradient(90deg, #000080, #1084d0); color: #fff; padding: 3px 6px; }
        .body { padding: 10px; height: 60px; }
        .once { width: 40px; height: 14px; background: #d33; animation: once 1s ease-out; }
        .loop { width: 30px; height: 30px; margin-top: 8px; background: url("${tile}"); animation: spin 2s linear infinite; }
        .tate { position: absolute; right: 30px; top: 30px; writing-mode: vertical-rl; font: 24px "Yu Mincho", serif; color: rgba(40,120,255,.8); }
        @keyframes once { from { transform: translateX(0); } to { transform: translateX(150px); } }
        @keyframes spin { to { transform: rotate(360deg); } }
      </style>
      <div class="win"><div class="body"><div class="once"></div><div class="loop"></div></div></div>
      <div class="tate"><ruby>縦書<rt>たてが</rt></ruby>きの文字</div>
      <svg style="position:absolute;left:300px;top:170px" width="80" height="80"><circle cx="40" cy="40" r="30" fill="none" stroke="#3c6" stroke-width="8"/></svg>`;
    return g.querySelector<HTMLElement>(".win")!;
  },
  draw({ t }, win) {
    win.style.transform = `perspective(600px) rotateY(${Math.sin(t) * 40}deg)`;
  },
});
