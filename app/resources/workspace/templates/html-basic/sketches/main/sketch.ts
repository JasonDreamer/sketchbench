import { defineSketch } from "@sketchbench/runtime";

// g は出力と同じ大きさの div。setup で要素と CSS を置き、draw で時刻 t の状態にする。
// CSS アニメーション(@keyframes)は、アプリが時刻 t に合わせて動かす。
export default defineSketch({
  mode: "pure",
  renderer: "html",
  params: {
    title: { type: "text", default: "Sketchbench" },
    color: { type: "color", default: "#9fd3ff" },
  },
  setup({ g, height }) {
    g.innerHTML = `
      <style>
        .card { position: absolute; left: 50%; top: 50%; padding: 0.6em 1em; border-radius: 0.3em;
                background: #14181f; color: #eef2f6; font: 600 ${height * 0.08}px "Yu Gothic UI", sans-serif; white-space: nowrap; }
        .bar { height: 0.08em; margin-top: 0.3em; background: var(--c); transform-origin: left;
               animation: grow 2s cubic-bezier(.2, .8, .2, 1) both; }
        @keyframes grow { from { transform: scaleX(0); } to { transform: scaleX(1); } }
      </style>
      <div class="card"><div class="title"></div><div class="bar"></div></div>`;
    return { card: g.querySelector<HTMLElement>(".card")!, title: g.querySelector<HTMLElement>(".title")! };
  },
  draw({ t, p }, { card, title }) {
    title.textContent = p.title;
    card.style.setProperty("--c", p.color);
    card.style.transform = `translate(-50%, -50%) rotate(${Math.sin(t) * 2}deg)`;
  },
});
