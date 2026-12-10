# Sketchbench 作業フォルダ

このフォルダは映像制作アプリ Sketchbench の作業フォルダです。1本の映像が `works/<作品名>/` の1フォルダで、保存するとアプリのプレビューに即座に反映されます。

## フォルダ構成

```
works/<作品名>/
  project.json       作品の正(解像度・fps・尺・レイヤー・paramsの値)
  sketches/<名前>/
    sketch.ts        描画コード(TypeScript)
    shader.fs        またはISFシェーダー(sketch.tsの代わり)
  effects/<名前>/shader.fs  この作品で使うエフェクト(ISF)
  assets/            画像・フォント・データなど
  .cache/            アプリが作るキャッシュ(触らない)
  renders/           書き出し先(触らない)
templates/           新規作品のひな形
effects/             エフェクトの棚(作品へ写して使う)
types/               型定義(アプリが更新するので編集しない)
```

## スケッチの書き方

描画は「時刻tの関数」として書きます。前のフレームの状態に頼らず、`t`(秒)と `frame` から毎回描くと、任意の時刻へのシークと書き出しが同じ結果になります。

```ts
import { defineSketch } from "@sketchbench/runtime";

export default defineSketch({
  mode: "pure",            // 時刻tだけで結果が決まるなら "pure"
  renderer: "p5",          // "canvas2d" | "webgl" | "p5" | "hydra" | "html"
  params: {
    count: { type: "int", default: 24, min: 3, max: 80 },
    color: { type: "color", default: "#9fd3ff" },
  },
  setup({ assets }) {
    return {};             // 戻り値は draw の第2引数になる
  },
  draw({ g, t, frame, width, height, p, rand }, state) {
    g.background(12);      // p5 なら g は p5 インスタンス
  },
  dispose(state) {},       // ホットリロード前に呼ばれる
});
```

| 名前 | 内容 |
| --- | --- |
| `g` | rendererのコンテキスト。canvas2d は CanvasRenderingContext2D、webgl は WebGL2RenderingContext、p5 は p5インスタンス、hydra は Hydra の関数の入れ物、html は出力と同じ大きさの div |
| `t` / `frame` | 秒とフレーム番号。書き出し時も同じ値 |
| `width` / `height` | 出力解像度(project.json の値) |
| `p` | params宣言の値。project.json の `layers[].params` で上書きできる |
| `rand` | シード固定の乱数。`rand()`、`rand.range(a, b)`、`rand.int(a, b)`、`rand.pick(配列)`、`rand.chance(確率)`、`rand.noise(x, y, z)` |
| `assets` | setupで使う。`assets.audio("song.wav")`、`assets.image("a.png")`、`assets.json("data.json")`、`assets.font("名前", "f.ttf")` は `assets/` 以下を読む |

paramsの型は float、int、bool、color、vec2、enum、text、file、curve、list\<text>。

### p5

- `g` が p5 インスタンスなので、`g.circle(...)`、`g.background(...)` のように書きます。グローバル関数(`circle()` など)は使えません
- アプリが `noLoop()` と `redraw()` で1フレームずつ駆動します。`createCanvas`、`frameRate`、`loop` は呼ばないでください
- 時間は `frameCount` や `millis()` より、引数の `t` と `frame` を使ってください

### Hydra

- `renderer: "hydra"`。`g.osc(10).rotate(0.5).out()` のように書きます。`const { osc, noise, src, o0, render } = g` と取り出せば、Hydra のコードをほぼそのまま使えます
- 式は `setup` で組みます。`draw` で `out()` を呼ぶとエラーになります(`mode: "sequential"` なら呼べる)。フレームごとに変わる値は `() => v.freq` のような関数で渡し、`draw` で `v` を書き換えます(`templates/hydra-basic`)
- `src(o0)`、`src(o1)`、`prev()` は前のフレームを読みます。`mode` は `"pure"` のままでよく、アプリが見分けて保存点から描き直します
- ほかのレイヤーを加工するには、`setup` で `g.src(g.s0)` を使い、`draw` で `const c = inputs.layer("bg"); if (c && g.s0.src !== c) g.s0.init({ src: c })` とします
- `a.fft`(マイク)と `mouse` は使えません。音には `assets.audio` の解析結果を関数で渡します

### HTML

- `renderer: "html"`。`g` は普通の div です。`setup` で `g.innerHTML` に要素と `<style>` を置き、`draw` で時刻 t の状態にします(`templates/html-basic`)。縦書き、ルビ、SVG、影、`perspective` などブラウザの表現が使えます
- CSS アニメーション(`@keyframes`)は、アプリがレイヤー時刻に合わせて動かします。`transition` は時刻だけで決まらないので、すぐ終わった状態になります
- `<style>` は文書全体に効きます。ほかの html レイヤーとぶつからないクラス名にし、`body` や `*` には書かないでください
- 画像は `assets.url("a.png")`、フォントは `assets.font()` で読みます。`<video>` と GIF は時刻に合わせられないので、`assets.video` を別のレイヤーで使います

### 音に合わせる

音声は `project.json` の `audio` に登録すると再生と書き出しに入り、スケッチからは `assets.audio()` で解析済みの値を時刻で引けます。リアルタイムの解析(Web AudioのAnalyserNode)は使わないでください。シークや書き出しで値がずれます。

```json
"audio": [{ "asset": "assets/song.wav", "offset": 0 }]
```

```ts
async setup({ assets }) {
  return { song: await assets.audio("song.wav") };
},
draw({ g, t }, { song }) {
  const kick = song.pulse(t, 0.15);     // ビートの瞬間に1、そこから減衰
  const low = song.band("low", t);     // 低音のエネルギー(0〜1)
  const b = song.beat(t);              // { index, phase, bar, beatInBar, downbeat }
},
```

| 関数 | 内容 |
| --- | --- |
| `rms(t)` | 音量(0〜1) |
| `band(名前, t)`(名前は "low"・"mid"・"high") | 帯域のエネルギー(0〜1)。low は〜200Hz、mid は200〜2000Hz、high は2000Hz〜 |
| `beat(t)` | 何拍目か、拍の中の進み具合、何小節目か、小節の何拍目か |
| `pulse(t, 減衰秒)` / `onset(t, 減衰秒)` | 直前のビート/オンセットから減衰する値 |
| `beats` / `downbeats` / `onsets` / `bpm` | 時刻の配列と推定BPM |

`offset` は作品のフレーム数です。`t` は作品の時刻なので、offset を変えてもスケッチは書き換えずに済みます。

### MIDI・イベント・マーカー・拍

```ts
async setup({ assets }) {
  return { drums: await assets.midi("drums.mid") };   // assets/drums.mid
},
draw({ t, events, section, beats }, { drums }) {
  const hit = drums.envelope({ note: 36 }, t, { decay: 0.25 }); // ノート36のADSR(0〜1)
  const notes = drums.notesAt(t);                             // 鳴っているノート
  const cc = drums.ccAt(1, t);                                // CC1の値(0〜1)
  const flash = events.since("block_appear", t) < 0.2;        // eventMap の名前で引く
  const k = section("drop", t);                               // マーカー区間内の0〜1(外は -1)
  const beat = beats(t);                                      // bpm からの拍単位の時刻
},
```

`project.json` に書くもの(時刻はフレーム):

```json
"bpm": 128,
"beatOffset": 12,
"markers": [{ "name": "intro", "start": 0 }, { "name": "drop", "start": 900, "end": 1800 }],
"eventMap": {
  "block_appear": { "midi": "assets/events.mid", "note": 36 },
  "flash": { "times": [1.5, 3.0] }
}
```

`eventMap` はノート番号と演出の名前の対応表です。割り当てを変えてもスケッチは書き換えずに済みます。

### 歌声合成のファイル(歌詞・母音・音の高さ)

Synthesizer V(`.svp`)、VOCALOID(`.vsqx`・`.vpr`)、OpenUtau(`.ustx`)、UTAU(`.ust`)、CeVIO(`.ccs`)、VoiSona(`.tssln`)、MusicXML(`.musicxml`)などを、そのまま `assets/` に置いて読めます(`templates/vocal-basic`)。

```ts
async setup({ assets }) {
  return { song: await assets.vocal("song.svp") };   // { offset: 秒, track: 番号か名前, gap: 秒 } も渡せる
},
draw({ t }, { song }) {
  const s = song.syllableAt(t);        // 歌っている1音。{ lyric, vowel, pitch, start, end, index, elapsed, progress } か null
  const p = song.phraseAt(t, 0.5);     // 歌っているフレーズ。{ text, syllables, … }。0.5秒は終わったあとも返す
  const y = song.pitchAt(t);           // 音の高さ(60 が C4、小数)。ビブラートやしゃくりを含む。歌っていなければ null
  const hit = Math.exp(-song.since(t) * 8);   // 歌い始めから減衰する値
},
```

- `vowel` は `"a"`・`"i"`・`"u"`・`"e"`・`"o"`・`"N"`(ん)。口の形を変えるときなどに使います。英語の歌詞では空のことがあります
- 伸ばす音符(「-」「+」「ー」)は前の音に含めます。音符のまま見るには `notes`・`noteAt(t)`(`slur: true` が伸ばす音符)を使います
- `gap`(既定 0.3)秒以上あくか、息の記号があると、次のフレーズになります
- ファイルの先頭は作品の0秒に合わせます。音声とずれるときは `offset` で合わせます(VOCALOID の前置きの小節は数えません)
- 歌詞を手で直したいときは、MCP の `import_vocal` かアセット画面の「歌詞をクリップにする」で、クリップトラックに並べます。トラックに `vowel`(text)と `pitch`(float)のフィールドがあれば、母音と音の高さも入ります

### クリップトラック(歌詞・テロップなど)

「どの時刻に何を」はアプリのタイムラインで作り、スケッチは宣言して読むだけにします。

```ts
export default defineSketch({
  tracks: { words: { fields: { text: "text", color: "color" }, tail: 0.5 } },
  draw({ g, t, tracks }) {
    for (const c of tracks.words.at(t)) {
      // c.value.text、c.progress(0〜1)、c.elapsed(秒)、c.after(終了後の秒)、c.index(通し番号)
    }
  },
});
```

クリップは `project.json` の `layers[].tracks.words` に id をキーにして入ります。JSONで直接足すときは配列で書けば、アプリが id を振ります(`{ "start": 120, "end": 180, "value": { "text": "あ" } }`)。

### キーフレーム

params の値と、クリップのフィールドの値は、そのままの値の代わりに `{ "value": 既定値, "keys": [...] }` と書くと時刻で動きます。スケッチ側は何も変えずに `p.density` や `c.value.size` が評価済みの値になります。

```json
"params": {
  "density": { "value": 0.4, "keys": [
    { "frame": 0, "value": 0, "ease": "easeInOut" },
    { "frame": 120, "value": 1 }
  ] }
}
```

- `frame` は params ならレイヤーの時刻、クリップのフィールドならクリップ開始からの相対フレームです(クリップを動かすとキーも一緒に動きます)
- `ease` はそのキーから次のキーまでの区間に効きます。`"linear"`(既定)、`"hold"`、`"easeIn"`、`"easeOut"`、`"easeInOut"`、または cubic-bezier の `[x1, y1, x2, y2]`
- float・int・vec2・color は補間し、それ以外の型(bool、enum、text など)は次のキーまで値を保ちます
- 最初のキーより前は最初のキーの値、最後のキーより後は最後のキーの値になります

アプリでは、パラメータパネルの項目にカーソルを乗せて `I` でキーを打ち、`Alt+I` で消します。キーのある項目の値を変えると、そのフレームにキーが打たれます。タイムラインの◆はドラッグで移動、`Delete` で削除、`E` でイージングを切り替えます。

### レイヤーの合成

`project.json` の `layers` は先頭が一番下で、後ろほど上に重なります。各レイヤーに次の設定を書けます(省略時の値はかっこ内)。

| キー | 内容 |
| --- | --- |
| `start` / `end` | 作品のフレームで、レイヤーが出る区間(0 / 尺) |
| `offset` / `speed` | レイヤー時刻の起点と速度(0 / 1)。スケッチの `t`・`frame` は `(作品のフレーム − start) × speed + offset` |
| `opacity` | 不透明度 0〜1(1)。キーフレーム可 |
| `blend` | `"normal"`・`"add"`・`"multiply"`・`"screen"`・`"difference"`("normal") |
| `transform` | `position`(出力のピクセル、中央)、`scale`(数値か `[x, y]`、1)、`rotation`(度、時計回り、0)、`anchor`(レイヤーのピクセル、中央)。どれもキーフレーム可 |
| `matte` | `{ "layer": "id", "mode": "alpha" }` で別のレイヤーのアルファか輝度で切り抜く(mode は alpha・alphaInverted・luma・lumaInverted)。マットに使ったレイヤーは単独では表示されない |
| `resolution` | 内部解像度 0.1〜1(1)。重いレイヤーだけ下げる。スケッチの `width`・`height` はこの倍率をかけた値 |
| `visible` | `false` で合成に入れない(true) |

```json
{ "id": "words", "sketch": "sketches/words", "start": 120, "blend": "screen",
  "transform": { "rotation": { "value": 0, "keys": [{ "frame": 0, "value": -5 }, { "frame": 30, "value": 0, "ease": "easeOut" }] } },
  "matte": { "layer": "mask", "mode": "luma" } }
```

合成の値(opacity と transform)とparamsのキーの `frame` はレイヤーのフレームです。レイヤーを動かすとキーも一緒に動きます。

ほかのレイヤーの描画結果は `inputs.layer("id")` でcanvasとして引けます(`g.drawImage(inputs.layer("bg"), 0, 0)` など)。引けるのは自分より下にあり、今のフレームで出ているレイヤーだけで、それ以外は null です。

音声・MIDI・`events`・`section`・`beats`・`tracks` の関数には、スケッチが受け取った `t`(レイヤー時刻)をそのまま渡せます。アプリが作品時刻に直して引きます。`markers` と、`song.beats` などの時刻の配列は作品時刻の秒です。

### 動画素材

`assets.video("clip.mp4")` で読み、`await clip.frameAt(t)` で t 秒のフレームを取って `g.drawImage` に渡します。フレームは番号で決まるので、シークしても書き出しても同じ絵になります。ProRes・DNxHR などの中間コーデックや可変フレームレートの素材は、アプリが最初に読み込むとき固定フレームレートのプロキシ(.cache/proxies/)を作ります(アルファは残る。初回は時間がかかります)。`templates/video-basic` が動画を画面に合わせて置く例です。

```ts
async setup({ assets }) {
  return { clip: await assets.video("clip.mov") };
},
async draw({ g, t, width, height }, { clip }) {
  const frame = await clip.frameAt(t);   // 動画の先頭からの秒。ずらすならレイヤーの offset か t を引く
  if (frame) g.drawImage(frame, 0, 0, width, height);
},
```

### 文字(縦書き・ルビ・モーラ・グリフ)

`import { text } from "@sketchbench/runtime"` の関数で、Canvas2Dにない縦書きとルビを組みます。位置を計算する関数と描く関数が分かれているので、1文字ずつ動かす演出にも使えます(p5 では `g.drawingContext` を渡します)。

```ts
async setup({ assets }) {
  await assets.font("Noto", "NotoSansJP.otf");           // CSSのフォントとして読み込む
  return { glyph: await assets.glyphs("NotoSansJP.otf") }; // 輪郭と点列
},
draw({ g, width }, { glyph }) {
  const v = text.layoutRuby(g, "｜東京《とうきょう》の夜《よる》", { x: width - 100, y: 80, size: 56, family: "Noto", vertical: true });
  text.drawPlaced(g, v.base, { family: "Noto" });  // 親文字
  text.drawPlaced(g, v.ruby, { family: "Noto" });  // ルビ
  const pts = glyph.points("歌", 100, 600, 400, 6);  // 輪郭に沿って6pxごとの点(輪郭ごとの配列)
},
```

| 関数 | 内容 |
| --- | --- |
| `layoutVertical` / `layoutHorizontal` | 文字ごとの位置(中心の x, y、回すか、何行目か)。縦書きは右から左へ。英数字・括弧・長音は90度回し、小書きの仮名と句読点は右上へ寄せる |
| `layoutRuby` | ルビつきの配置。記法は青空文庫と同じ「｜親文字《るび》」「漢字《るび》」 |
| `drawPlaced` | 置いた文字を描く(色は先に `g.fillStyle` で) |
| `moras` | 仮名をモーラに分ける(「きょう」→「きょ」「う」) |
| `assets.glyphs(path)` | フォントファイルの `path`(Path2D と命令)、`glyphs`(1文字ずつ)、`points`(等間隔の点)、`width` |

フォントは作品の `assets/` に置いてください(システムのフォントは書き出す環境で変わることがあります)。

### 状態を持つ表現(stateful)

粒子や物理のように前のフレームの結果から次を作る表現は、状態を `setup` で作り、`simulate` で1フレームずつ進め、`draw` では読むだけにします。アプリが2秒ごとに状態を複製して保存点にし、シークでは直前の保存点から計算し直すので、どの時刻へ飛んでも、書き出しでも同じ結果になります。

```ts
export default defineSketch({
  mode: "stateful",
  renderer: "canvas2d",
  setup() {
    return { x: new Float32Array(1000), y: new Float32Array(1000), n: 0 };
  },
  simulate(s, { dt, p, rand, frame }) {
    // フレーム0から順に1回ずつ呼ばれる。s を書き換えるか、新しい状態を返す
  },
  draw({ g }, s) {
    // s を読んで描くだけ(書き換えない)
  },
});
```

- 状態は複製できるデータ(オブジェクト・配列・型付き配列・Map・Set)で持ちます。関数やクラスのインスタンス、canvas は入れられません
- 乱数は引数の `rand` を使います(シードとフレーム番号で決まる)
- params やクリップを変えると保存点を作り直すので、長い作品の後半では最初の表示に時間がかかります

### MIDIコントローラーでparamsを動かす

`project.json` の `ccMap` に `"レイヤー.param": { "cc": 1, "min": 0, "max": 1 }` を書くか、アプリの「MIDI」→「学習」で割り当てます。プレビュー中はコントローラーの値で動き、録音すると `source` に録音ファイルが入り、書き出しではその値を使います。スケッチからライブのMIDI入力は直接読めません(書き出しで結果が変わるため)。

### シェーダー(ISF)

`sketch.ts` の代わりに `shader.fs` を置くとシェーダーモードになります。先頭のJSONで入力を宣言し、`TIME`、`RENDERSIZE`、`FRAMEINDEX`、`isf_FragNormCoord` が使えます。入力型は float、bool、long、color、point2D、event、image です。image 型の入力には、同じ名前のレイヤー(自分より下にあり、今のフレームで出ているもの)の絵が入ります。`PASSES` の複数パス(`TARGET`、`WIDTH`・`HEIGHT`、`FLOAT`、`PERSISTENT`)も使えます。`PERSISTENT` のバッファを使うと前のフレームの結果を読めます(フィードバック)。アプリが2秒ごとにバッファを保存しておき、シークしたときはそこから描き直すので、プレビューと書き出しで同じ絵になります(モーションブラーはかからない)。

### プリコンポーズ(別の作品を重ねる)

レイヤーに `sketch` の代わりに `"comp": "../<作品名>"` と書くと、`works/` の中の別の作品を1枚のレイヤーとして置けます。足すときは MCP の `add_precomp` を使います(循環する参照は断られます)。

- 参照先は自分の大きさ・fps で描かれ、出力の中央に置かれます(位置・スケール・回転・不透明度・マット・エフェクトは普通のレイヤーと同じ)。参照先の尺を過ぎると透明になります
- レイヤーの `offset` で参照先のどこから使うかを決められます(`speed` も効きます)
- 参照先の音声も一緒にミックスされます(`speed` が 1 のときだけ)
- 参照先の作品を直すと、置いた側のプレビューにもすぐ反映されます

### エフェクト

レイヤーの描画結果に ISF のフィルタを順にかけます。project.json のレイヤーに `"effects": [{ "shader": "effects/bloom", "params": { "intensity": 1.5 }, "enabled": true }]` と並べ、上から順にかかります。足すときは MCP の `add_effect` を使うと、作業フォルダの `effects/` の棚から作品の `effects/<名前>/` へ写してレイヤーに足します(棚: bloom、blur、chromatic、grain、vignette、grade、trails(残像。前のフレームを使うフィードバック)。`list_effects` で一覧)。

- エフェクトのシェーダーは image 型の `inputImage` を受ける ISF です。自分で書くなら作品の `effects/<名前>/shader.fs` に置いて `shader` にその場所を書きます
- params はキーフレームにできます。`set_keyframes` の `property` は `effects.<番号>.<名前>`(例 `effects.1.intensity`)
- `inputs.layer()` で引けるのは、エフェクトをかける前の絵です

## 守ること

- `Math.random()` と `Date.now()` より、引数の `rand` と `t` を使ってください。どちらも差し替え済みで結果は同じですが、意図が読みやすくなります
- 前のフレームの結果を使う表現(粒子・物理・蓄積)は `mode: "stateful"` と `simulate` で書いてください(「状態を持つ表現」)。`mode: "sequential"` は既存のコードをそのまま動かすためのもので、戻るシークのたびに先頭から描き直します
- 外部のURLから素材やライブラリを読み込まないでください。素材は `assets/` に置きます。使えるライブラリは同梱の `p5` だけです(今後増えます)
- `project.json` は人もアプリも編集します。書き換えるときはJSONとして正しい形を保ち、知らないキーは消さないでください
- `types/`、`.cache/`、`renders/` は編集しないでください

## テンプレート

| 名前 | 内容 |
| --- | --- |
| `templates/p5-basic` | p5で円を回す |
| `templates/canvas2d-basic` | Canvas2Dで線を流す |
| `templates/hydra-basic` | Hydra の模様に前のフレームを混ぜる |
| `templates/html-basic` | HTML と CSS アニメーションで題名を出す |
| `templates/video-basic` | 動画素材を画面に合わせて置く |
| `templates/shader-basic` | ISFで同心円を描く |

新しい作品は、テンプレートのフォルダを `works/<作品名>/` に複製して作ります(アプリの「新規」でも同じことができます)。

## 確かめ方(MCP)

Sketchbench のMCPサーバー(`sketchbench`)につながっていれば、人の操作なしに確かめられます。スケッチを直したら、完了を報告する前に必ず次を行ってください。

1. `get_diagnostics`: 変換エラー、型エラー(TypeScript 7)、project.json の検証エラー、実行時の例外、描画時間
2. `render_frames`(指定した秒やフレームの画像)か `render_contact_sheet`(区間をn枚並べた1枚)で見た目を確かめる
3. 直したらもう一度 1 と 2

| ツール | 内容 |
| --- | --- |
| `list_works` / `get_work` / `list_templates` | 作品の一覧、project.json と宣言、テンプレートの一覧 |
| `create_work` / `add_sketch` | テンプレートから作品を作る、作品にスケッチとレイヤーを足す |
| `render_frames` / `render_contact_sheet` | 描いた画像を返す(長辺1024pxのJPEG) |
| `get_diagnostics` / `inspect_asset` | 診断、素材の中身(音声のBPM・ビート、MIDIのノートなど) |
| `set_params` / `set_keyframes` / `update_layer` / `set_layers` / `set_event_map` / `get_tracks` / `set_clips` | project.json を変える(直接書かずにこれを使う)。`set_keyframes` は params・クリップのフィールド・合成の値(`property`)のキーを丸ごと置き換え、`update_layer` はレイヤー1つの設定を部分的に変える |
| `import_vocal` | 歌声合成のファイルの歌詞を、時刻どおりにクリップトラックへ並べる(`unit`: syllable・phrase)。中身は `inspect_asset` で見る |
| `export` | 動画・GIF・連番・音声を書き出し、終わるまで待つ。形式と設定は「書き出し」 |
| `export_timing` | 映像は書き出さず、AE・Blender 用のタイミングデータだけを書く |
| `queue_add` / `queue_list` / `queue_cancel` | レンダーキュー。`export` と同じ仕様を配列で積み、登録順に1つずつ書き出す(16:9 と 9:16 などをまとめて)。積んだらすぐ返るので、`queue_list` で状態を見る |
| `list_history` / `restore_history` | 履歴(git)の一覧と巻き戻し(その作品だけ) |
| `set_project` / `set_timing` / `set_audio` | 作品の大きさ・fps・尺、BPMと拍0とマーカー(区間)、音声トラック(作品の assets/ に置いたファイル) |
| `set_loop` / `relink_asset` | ループ範囲を決める。リンク切れの素材(get_diagnostics の `missingAssets`)を付け替える(作品の外のファイルは assets/ に写す) |
| `add_precomp` | 別の作品をレイヤーとして重ねる(プリコンポーズ) |
| `list_effects` / `add_effect` | エフェクトの棚の一覧と入力、棚のエフェクトを作品へ写してレイヤーの最後に足す(`params` も渡せる) |
| `get_ui_context` | 人がアプリで指し示しているもの(作品、フレーム、選んだクリップ、プレビュー上で Alt+ドラッグで囲んだ範囲)と画像 |

スケッチのファイル(sketch.ts、shader.fs)は直接編集してかまいません。保存すると5秒後に履歴へ自動でコミットされ、MCPのツールで変えた分はツール呼び出しごとにコミットされます。

### MCPサーバーの登録

アプリに同梱の `sb.exe` を、標準入出力のMCPサーバーとして登録します(アプリが起動していなければ、ウィンドウを出さずに起動します)。

- Claude Code: `claude mcp add sketchbench -- <sb.exe のパス> mcp`
- Codex: `codex mcp add sketchbench -- <sb.exe のパス> mcp`、または `~/.codex/config.toml` に

```toml
[mcp_servers.sketchbench]
command = "<sb.exe のパス>"
args = ["mcp"]
```

## 書き出し

`export`・`queue_add`・`sb render` は同じ設定を受け取ります(例: `sb render <作品> --format webm --quality max --from 0 --to 300`)。その形式で使えない設定を渡すと、使える値を添えて断ります。

| `format` | `codec`(先頭が既定) | 色深度 `depth` | 透明 | 用途 |
| --- | --- | --- | --- | --- |
| `mp4` | `h264`・`h265`・`av1` | 8(h265・av1 は 10 も) | なし | 投稿・確認 |
| `webm` | `vp9`・`av1` | 8(av1 は 10 も) | vp9 だけ | Webページ・配信 |
| `prores` | `4444`・`4444xq`・`422hq`・`422`・`422lt`・`422proxy` | 16・8(渡す深度) | 4444・4444xq | 編集ソフト |
| `dnxhr` | `hqx`・`444`・`hq`・`sq`・`lb` | 16・8(渡す深度) | なし | 編集ソフト |
| `gif`・`webp`・`apng` | | 8 | あり(gif は透明か不透明かだけ) | 短いループ |
| `png`・`tiff` | | 8・16 | あり | 連番・静止画 |
| `jpeg` | | 8 | なし | 連番・静止画 |
| `exr` | | 16・32(浮動小数) | あり(プリマルチプライド) | 合成 |
| `wav`・`flac`・`mp3` | | wav 24・16・32、flac 24・16 | | 音声だけ |

- 範囲: `from`・`to`(フレーム)。`still: true` なら `from` の1フレームだけを1つのファイルにする(連番の形式)
- 大きさ: `width`・`height` はその大きさでスケッチを描く(スケッチには新しい `width`・`height` が渡る)。`scale`(0.05〜1)は作品の大きさで描いてから縮めるので、px で書いた線や文字の比率が変わらない(png・exr 以外)
- `fps`: 作品より低いフレームレートにする(例: 作品が30、GIF は15)
- 画質: `quality` の low・medium・high(既定)・max。mp4・webm は `bitrate`(Mbps)でも指定できる
- 透明: `alpha: "none"` で黒の上に重ねて不透明にする。png は `"premultiplied"` も選べる
- `gif`・`webp`・`apng`: `repeat: false` で1回だけ再生。gif は `dither`(diffusion・ordered・none)で色の減らし方を選ぶ
- 音声: 音声を持つ動画は `audio: false` で外せる。`loudness`(`{ lufs: -14 }` など)で音量を揃える。トゥルーピークは -1 dBTP に抑える
- `motionBlur`: `{ samples, shutter }`。pure のスケッチだけにかかる
- `name`: ファイル名の末尾に付ける

## AE・Blender での仕上げ

`export` の `timing: true` は、映像の隣に `<名前>_ae.jsx` と `<名前>_blender.py` を書きます。中身は `markers`、`bpm` の拍、`eventMap` のイベント、クリップトラックです。時刻は書き出した範囲の先頭が0で、イベントと拍は、スケッチが反応する最初のフレームに置きます。

- AE: ファイル > スクリプト > スクリプトファイルの実行 で `.jsx` を選びます。開いているコンポジション(なければ新しく作る)に、映像と、マーカー付きのヌル `SB <名前>` が入ります。拍とイベントのヌルはスライダー `hit`(起きた瞬間に強さ0〜1、0.25秒で0)と `count`(それまでの回数)を持ち、`thisComp.layer("SB beat").effect("hit")("Slider")` のようにエクスプレッションで使えます
- Blender: テキストエディタで `.py` を開いて実行します。マーカーとクリップはタイムラインのマーカーに、拍とイベントはエンプティ `SB <名前>` のプロパティ `hit`・`count` のキーフレームになります。シーンの fps・解像度・範囲も作品に合わせます(合わせたくなければ、先頭の `MATCH_SCENE` を `False` にする)

EXR は、sRGB の値をリニアに直し、プリマルチプライドアルファで書きます。1を超える明るさも残ります。カラーマネジメントを使わない AE で読むときは `transfer: "srgb"` にすると、作品と同じ明るさになります。16bit 以上の書き出しでは、`shader` と `webgl` のレイヤーとエフェクトも16bit浮動小数で描きます。`canvas2d`・`p5`・`hydra`・`html` のレイヤーは8bitです。
