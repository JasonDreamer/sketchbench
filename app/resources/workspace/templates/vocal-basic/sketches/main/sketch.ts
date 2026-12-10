import { defineSketch } from "@sketchbench/runtime";

// 歌声合成のファイル(assets/song.ustx)の歌詞を、歌のとおりに出す。
// 文字の高さは音の高さ、光るのは歌っている間、線はビブラートやしゃくりも含めた音の高さ。
// 自分の曲で使うときは、書き出した音声と .svp・.vsqx・.ustx などを assets/ に置いて、下の名前を変える。
export default defineSketch({
  mode: "pure",
  renderer: "canvas2d",
  params: {
    size: { type: "float", default: 84, min: 20, max: 200 },
    base: { type: "color", default: "#55607a" },
    lit: { type: "color", default: "#ffd166" },
  },

  async setup({ assets }) {
    return { song: await assets.vocal("song.ustx") };
  },

  draw({ g, t, width, height, p }, { song }) {
    g.fillStyle = "#11141c";
    g.fillRect(0, 0, width, height);

    // 歌い終わっても 0.4 秒は残す
    const phrase = song.phraseAt(t, 0.4);
    if (!phrase) return;
    const x = (time: number) => width * (0.1 + (0.8 * (time - phrase.start)) / (phrase.end - phrase.start));
    const keys = phrase.syllables.map((s) => s.pitch);
    const middle = (Math.min(...keys) + Math.max(...keys)) / 2;
    const y = (pitch: number) => height / 2 - (pitch - middle) * height * 0.035;
    g.globalAlpha = 1 - phrase.after / 0.4;

    // 今までに歌った音の高さ
    g.strokeStyle = p.lit;
    g.lineWidth = 3;
    g.beginPath();
    let drawing = false;
    for (let s = phrase.start; s <= Math.min(t, phrase.end); s += 0.01) {
      const pitch = song.pitchAt(s);
      if (pitch === null) drawing = false;
      else if (drawing) g.lineTo(x(s), y(pitch) + p.size * 0.7);
      else g.moveTo(x(s), y(pitch) + p.size * 0.7), (drawing = true);
    }
    g.stroke();

    g.textAlign = "left";
    g.textBaseline = "middle";
    for (const s of phrase.syllables) {
      const singing = t >= s.start && t < s.end;
      // 歌い始めに少し跳ねる
      const pop = singing ? Math.exp(-(t - s.start) * 10) : 0;
      g.fillStyle = t >= s.start ? p.lit : p.base;
      g.font = `700 ${p.size * (1 + pop * 0.3)}px "Yu Gothic", "Meiryo", sans-serif`;
      g.fillText(s.lyric, x(s.start), y(s.pitch) - pop * 20);
    }
  },
});
