//! 歌声合成のプロジェクト(.svp・.vsqx・.vpr・.ustx・.ust など)の読み込み。
//! 形式の違いは utaformatix-ts が吸収する。JavaScript なので、非表示のページ(ランタイムの vocal-host.ts)で1回だけ読み、
//! 結果(UtaFormatix Data)を .cache/vocal/ に残す。秒への変換・歌詞の整理・フレーズ分けはここで行い、
//! スケッチ・UI・MCP は同じ結果を使う。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use crate::core::{Core, SKETCH_ARGS};
use crate::{edit, workspace};

/// 読める拡張子(utaformatix-ts の対応形式のうち、MIDI を除いたもの)
pub const EXTENSIONS: [&str; 13] = ["svp", "s5p", "vsqx", "vpr", "vsq", "ustx", "ust", "ccs", "tssln", "ppsf", "dv", "musicxml", "ufdata"];

/// この秒数以上あくと、次のフレーズにする
pub const DEFAULT_GAP: f64 = 0.3;

pub type Waiters = Mutex<std::collections::HashMap<String, Sender<Result<String, String>>>>;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Note {
    /// 歌詞(VCV の前の母音や発音の注記を除いたもの)。前の音を伸ばす音符では空か「ー」
    pub lyric: String,
    /// ファイルに書かれていた歌詞
    pub raw: String,
    pub phoneme: String,
    /// "a"・"i"・"u"・"e"・"o"・"N"(ん)。分からなければ空
    pub vowel: String,
    /// 前の音を伸ばす音符(「-」「+」「ー」)
    pub slur: bool,
    /// MIDI のノート番号(60 が C4)
    pub pitch: f64,
    pub start: f64,
    pub end: f64,
    /// 何番目のフレーズか(0から)
    pub phrase: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Track {
    pub name: String,
    pub notes: Vec<Note>,
    /// [時刻(秒), 音の高さ(ノート番号、小数)]。ビブラートやしゃくりを含む。ファイルになければ空
    pub pitch: Vec<(f64, f64)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Song {
    pub name: String,
    pub duration: f64,
    /// [時刻, BPM]
    pub tempos: Vec<(f64, f64)>,
    pub tracks: Vec<Track>,
}

// ---------------------------------------------------------------- 読み込み

/// 歌声合成のファイルを読む。gap はフレーズを分ける間(秒)
pub fn load(core: &Arc<Core>, work: &str, rel: &str, gap: f64) -> Result<Song, String> {
    let dir = workspace::work_dir(&core.ws, work).ok_or(format!("作品 {work} がない"))?;
    let file = workspace::safe_rel(&dir, rel).ok_or("作品の外は読めない")?;
    let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("{rel} は歌声合成のファイルとして読めない(使えるのは {})", EXTENSIONS.join("・")));
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("{rel}: {e}"))?;
    let cached = cache_path(&dir, &ext, &bytes)?;
    // 同じファイルを同時に頼まれても、読むのは1回にする
    static ONE: Mutex<()> = Mutex::new(());
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let text = match std::fs::read_to_string(&cached) {
        Ok(t) => t,
        Err(_) => {
            let t = parse_in_page(core, work, rel)?;
            std::fs::write(&cached, &t).map_err(|e| e.to_string())?;
            t
        }
    };
    drop(one);
    let uf: Value = serde_json::from_str(&text).map_err(|e| format!("{rel}: {e}"))?;
    Ok(song(&uf, gap))
}

/// 中身で決まる名前(ファイルが変わったら読み直す)
fn cache_path(dir: &Path, ext: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let mut h = blake3::Hasher::new();
    h.update(ext.as_bytes());
    h.update(bytes);
    let d = dir.join(".cache").join("vocal");
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d.join(format!("{}.json", &h.finalize().to_hex()[..16])))
}

/// 非表示のページで utaformatix-ts に読ませる
fn parse_in_page(core: &Arc<Core>, work: &str, rel: &str) -> Result<String, String> {
    let id = format!("vocal-{}", core.next_id());
    let (tx, rx) = channel();
    core.vocal_waiters.lock().unwrap().insert(id.clone(), tx);
    let file: String = tauri::Url::parse_with_params("http://x/", [("file", rel)]).map_err(|e| e.to_string())?.query().unwrap_or("").into();
    let url = core.host_url(&id, work, "vocal", &format!("&{file}"));
    let built = WebviewWindowBuilder::new(&core.app, &id, WebviewUrl::External(url))
        .title(&id)
        .data_directory(core.data.join("webview").join("export"))
        .additional_browser_args(SKETCH_ARGS)
        .inner_size(320.0, 180.0)
        .visible(false)
        .build();
    let r = match built {
        Ok(_) => rx.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|_| Err("読み込みが時間切れ(60秒)".into())),
        Err(e) => Err(e.to_string()),
    };
    core.vocal_waiters.lock().unwrap().remove(&id);
    if let Some(w) = core.app.get_webview_window(&id) {
        let _ = w.close();
    }
    r.map_err(|e| format!("{rel} を読めない: {e}"))
}

/// ページからの結果(scheme.rs の /vocal/done と /vocal/fail)
pub fn done(core: &Arc<Core>, id: &str, r: Result<String, String>) -> Result<(), String> {
    core.vocal_waiters.lock().unwrap().remove(id).ok_or("待っている読み込みがない")?.send(r).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- 整理

/// テンポの列から、ティックを秒にする(UtaFormatix Data は4分音符が480ティック)。要素は (ティック, 秒, 1ティックの秒数)
struct TempoMap(Vec<(f64, f64, f64)>);

impl TempoMap {
    fn new(project: &Value) -> Self {
        let mut src: Vec<(f64, f64)> = project["tempos"].as_array().into_iter().flatten().filter_map(|t| Some((t["tickPosition"].as_f64()?, t["bpm"].as_f64()?))).filter(|t| t.1 > 0.0).collect();
        src.sort_by(|a, b| a.0.total_cmp(&b.0));
        if src.first().is_none_or(|t| t.0 > 0.0) {
            src.insert(0, (0.0, src.first().map_or(120.0, |t| t.1)));
        }
        let mut out: Vec<(f64, f64, f64)> = vec![];
        for (tick, bpm) in src {
            let sec = out.last().map_or(0.0, |l| l.1 + (tick - l.0) * l.2);
            out.push((tick, sec, 60.0 / bpm / 480.0));
        }
        TempoMap(out)
    }

    fn sec(&self, tick: f64) -> f64 {
        let s = self.0.iter().rev().find(|s| s.0 <= tick).unwrap_or(&self.0[0]);
        round(s.1 + (tick - s.0) * s.2)
    }
}

fn round(v: f64) -> f64 {
    (v * 1e5).round() / 1e5
}

fn song(uf: &Value, gap: f64) -> Song {
    let p = &uf["project"];
    let map = TempoMap::new(p);
    let tracks: Vec<Track> = p["tracks"].as_array().into_iter().flatten().map(|t| track(t, &map, gap)).filter(|t| !t.notes.is_empty()).collect();
    Song {
        name: p["name"].as_str().unwrap_or("").into(),
        duration: tracks.iter().flat_map(|t| t.notes.last()).map(|n| n.end).fold(0.0, f64::max),
        tempos: map.0.iter().map(|t| (round(t.1), round(60.0 / 480.0 / t.2))).collect(),
        tracks,
    }
}

fn track(t: &Value, map: &TempoMap, gap: f64) -> Track {
    let mut raw: Vec<(f64, f64, f64, &str, &str)> = t["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n["tickOn"].as_f64()?, n["tickOff"].as_f64()?, n["key"].as_f64()?, n["lyric"].as_str().unwrap_or(""), n["phoneme"].as_str().unwrap_or(""))))
        .collect();
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut notes: Vec<Note> = vec![];
    let mut phrase = 0;
    // 息や休みの記号が間にあったら、短くてもフレーズを分ける
    let mut rested = false;
    for &(on, off, pitch, text, phoneme) in &raw {
        let (lyric, slur) = match clean(text) {
            Lyric::Rest => {
                rested = true;
                continue;
            }
            Lyric::Slur(s) => (s, true),
            Lyric::Text(s) => (s, false),
        };
        let (start, end) = (map.sec(on), map.sec(off));
        let last = notes.last();
        let fresh = last.is_some_and(|l| rested || start - l.end >= gap);
        if fresh {
            phrase += 1;
        }
        // フレーズの頭にある伸ばす記号は、伸ばす相手がいないので普通の音として扱う
        let slur = slur && last.is_some() && !fresh;
        let vowel = if slur { last.map(|l| l.vowel.clone()).unwrap_or_default() } else { vowel_of(phoneme, &lyric) };
        rested = false;
        notes.push(Note { lyric, raw: text.into(), phoneme: phoneme.into(), vowel, slur, pitch, start, end, phrase });
    }
    // 音の高さ。音符からの差で持つ形式は、その時刻の音符の高さを足して絶対値にする
    let absolute = t["pitch"]["isAbsolute"].as_bool().unwrap_or(true);
    let mut pitch: Vec<(f64, f64)> = vec![];
    for (tick, v) in t["pitch"]["ticks"].as_array().into_iter().flatten().zip(t["pitch"]["values"].as_array().into_iter().flatten()) {
        let Some(tick) = tick.as_f64() else { continue };
        let i = raw.partition_point(|n| n.0 <= tick);
        let key = raw.get(i.saturating_sub(1)).map(|n| n.2);
        // 値がない点は「音符のとおり」
        let v = match (v.as_f64(), key) {
            (Some(v), _) if absolute => v,
            (Some(v), Some(k)) => k + v,
            (None, Some(k)) => k,
            _ => continue,
        };
        pitch.push((map.sec(tick), (v * 1000.0).round() / 1000.0));
    }
    Track { name: t["name"].as_str().unwrap_or("").into(), notes, pitch }
}

#[derive(Debug, PartialEq)]
enum Lyric {
    Text(String),
    Slur(String),
    Rest,
}

/// ソフトごとの書き方の違いを除いた歌詞
fn clean(text: &str) -> Lyric {
    let mut s = text.trim();
    // OpenUtau の発音の注記「か[k a]」
    if let Some((a, _)) = s.split_once('[') {
        s = a.trim();
    }
    // VCV「a か」「- か」
    if let Some((head, rest)) = s.split_once([' ', '\u{3000}']) {
        if ["a", "i", "u", "e", "o", "n", "N", "-"].contains(&head) {
            s = rest.trim();
        }
    }
    match s {
        "" | "R" | "r" | "br" | "AP" | "SP" | "pau" | "sil" | "息" | "吸" => Lyric::Rest,
        "-" => Lyric::Slur(String::new()),
        "ー" | "〜" => Lyric::Slur("ー".into()),
        s if s.starts_with('+') => Lyric::Slur(String::new()),
        s => Lyric::Text(s.into()),
    }
}

/// 母音。発音記号があればその最後の音、なければ歌詞の最後の仮名かローマ字から決める
fn vowel_of(phoneme: &str, lyric: &str) -> String {
    let symbols: Vec<&str> = phoneme.split_whitespace().collect();
    let by_phoneme = match symbols.last().copied().unwrap_or("") {
        v @ ("a" | "i" | "u" | "e" | "o") => v,
        "M" | "U" => "u",
        "I" => "i",
        // VOCALOID の「ん」は、次の音で記号が変わる
        "N" | "N\\" | "J" | "n" | "m" | "N'" | "m'" if symbols.len() == 1 => "N",
        _ => "",
    };
    if !by_phoneme.is_empty() {
        return by_phoneme.into();
    }
    const KANA: [(&str, &str); 6] = [
        ("a", "あかさたなはまやらわがざだばぱぁゃゎ"),
        ("i", "いきしちにひみりゐぎじぢびぴぃ"),
        ("u", "うくすつぬふむゆるゔぐずづぶぷぅゅ"),
        ("e", "えけせてねへめれゑげぜでべぺぇ"),
        ("o", "おこそとのほもよろをごぞどぼぽぉょ"),
        ("N", "ん"),
    ];
    for c in lyric.chars().rev() {
        // 片仮名は平仮名に揃える
        let h = if ('ァ'..='ヴ').contains(&c) { char::from_u32(c as u32 - 0x60).unwrap_or(c) } else { c };
        if let Some((v, _)) = KANA.iter().find(|(_, set)| set.contains(h)) {
            return v.to_string();
        }
        if h != 'っ' && h != 'ー' {
            break;
        }
    }
    // ローマ字の1音(子音3つまで + 母音)だけ。英単語の綴りからは母音を決めない
    let low = lyric.to_ascii_lowercase();
    if low == "n" {
        return "N".into();
    }
    match low.char_indices().last() {
        Some((i, c)) if "aiueo".contains(c) && i <= 3 && low[..i].chars().all(|c| c.is_ascii_alphabetic() && !"aiueo".contains(c)) => c.to_string(),
        _ => String::new(),
    }
}

/// 1音(伸ばす音符は前の音に含める)
struct Syllable<'a> {
    text: String,
    note: &'a Note,
    end: f64,
}

fn syllables(notes: &[Note]) -> Vec<Syllable<'_>> {
    let mut out: Vec<Syllable> = vec![];
    for n in notes {
        match out.last_mut() {
            Some(s) if n.slur => {
                s.end = n.end;
                s.text.push_str(&n.lyric);
            }
            _ => out.push(Syllable { text: n.lyric.clone(), note: n, end: n.end }),
        }
    }
    out
}

/// 歌詞をつなぐ。ローマ字や英単語どうしの間には空白を入れる
fn join<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    for p in parts {
        if word(out.chars().last()) && word(p.chars().next()) {
            out.push(' ');
        }
        out.push_str(p);
    }
    out
}

/// フレーズごとの (開始, 終了, 歌詞, 最初の音符)
fn phrases(notes: &[Note]) -> Vec<(f64, f64, String, &Note)> {
    syllables(notes).chunk_by(|x, y| x.note.phrase == y.note.phrase).map(|c| (c[0].note.start, c[c.len() - 1].end, join(c.iter().map(|s| s.text.as_str())), c[0].note)).collect()
}

// ---------------------------------------------------------------- クリップにする

#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportVocal {
    /// 歌声合成のファイル(例 "assets/song.svp")
    pub path: String,
    /// 入れる先のレイヤー
    pub layer: String,
    /// 入れる先のクリップトラック
    pub track: String,
    /// 歌詞を入れるフィールド。省略すると最初の text 型
    #[serde(default)]
    pub field: Option<String>,
    /// "syllable"(1音ずつ、既定)か "phrase"(間があくまでを1つに)
    #[serde(default)]
    pub unit: Option<String>,
    /// ファイルの中の何番目の歌か(0から、既定 0。inspect_asset で一覧)
    #[serde(default)]
    pub vocal_track: usize,
    /// ファイルの先頭を置く作品の時刻(秒、既定 0)。負でもよい
    #[serde(default)]
    pub offset: f64,
    /// フレーズを分ける間(秒、既定 0.3)
    #[serde(default)]
    pub gap: Option<f64>,
    /// true ならトラックの今のクリップを消してから入れる
    #[serde(default)]
    pub replace: bool,
}

/// 歌詞をクリップにする操作を作る。トラックに vowel・pitch という名前のフィールドがあれば、母音と音の高さも入れる
pub fn import_op(core: &Arc<Core>, work: &str, a: ImportVocal) -> Result<edit::Op, String> {
    let dir = workspace::work_dir(&core.ws, work).ok_or(format!("作品 {work} がない"))?;
    let p = workspace::read_project(&dir)?;
    let layer = p.layers.iter().find(|l| l.id == a.layer).ok_or(format!("レイヤー {} がない", a.layer))?;
    let decl = crate::read_declarations(&dir)[&layer.sketch]["tracks"][&a.track]["fields"].clone();
    let fields = decl.as_object().ok_or(format!("レイヤー {} のスケッチは、クリップトラック {} を宣言していない(宣言したばかりなら、一度プレビューか render_frames で読み込む)", a.layer, a.track))?;
    let field = match &a.field {
        Some(f) if fields.contains_key(f) => f.clone(),
        Some(f) => return Err(format!("フィールド {f} がない(あるのは {})", fields.keys().cloned().collect::<Vec<_>>().join("・"))),
        None => fields.iter().find(|(_, t)| *t == "text").map(|(k, _)| k.clone()).ok_or(format!("トラック {} に text 型のフィールドがない", a.track))?,
    };
    let song = load(core, work, &a.path, a.gap.unwrap_or(DEFAULT_GAP))?;
    let vocal = song.tracks.get(a.vocal_track).ok_or(format!("歌 {} がない(歌のあるトラックは {} 本)", a.vocal_track, song.tracks.len()))?;
    let value_of = |text: String, n: &Note| {
        let mut v = json!({});
        if fields.contains_key("vowel") {
            v["vowel"] = json!(n.vowel);
        }
        if fields.contains_key("pitch") {
            v["pitch"] = json!(n.pitch);
        }
        v[&field] = json!(text);
        v
    };
    let spans: Vec<(f64, f64, Value)> = match a.unit.as_deref().unwrap_or("syllable") {
        "syllable" => syllables(&vocal.notes).into_iter().map(|s| (s.note.start, s.end, value_of(s.text, s.note))).collect(),
        "phrase" => phrases(&vocal.notes).into_iter().map(|(s, e, text, n)| (s, e, value_of(text, n))).collect(),
        u => return Err(format!("unit は syllable か phrase(指定は {u})")),
    };
    let clips = place(spans, p.fps_f64(), a.offset, p.duration as i64);
    if clips.is_empty() {
        return Err("作品の尺の中に入る歌詞がない(offset を確かめる)".into());
    }
    Ok(edit::Op::SetClips { layer: a.layer, track: a.track, add: clips, update: vec![], delete: vec![], replace: a.replace })
}

/// 秒の区間をフレームにする。続いている音は、前の終わりと次の始まりが同じフレームになる。尺の外は切る
fn place(spans: Vec<(f64, f64, Value)>, fps: f64, offset: f64, duration: i64) -> Vec<Value> {
    let frame = |s: f64| ((s + offset) * fps).round() as i64;
    spans
        .into_iter()
        .filter_map(|(s, e, value)| {
            let (a, b) = (frame(s), frame(e).max(frame(s) + 1));
            (b > 0 && a < duration).then(|| json!({ "start": a.max(0), "end": b.min(duration), "value": value }))
        })
        .collect()
}

/// inspect_asset 用の要約(歌詞はフレーズごと)
pub fn summary(song: &Song) -> Value {
    let tracks: Vec<Value> = song
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let keys = || t.notes.iter().map(|n| n.pitch);
            json!({
                "index": i, "name": t.name, "notes": t.notes.len(), "hasPitchCurve": !t.pitch.is_empty(),
                "pitchRange": [keys().fold(f64::INFINITY, f64::min), keys().fold(f64::NEG_INFINITY, f64::max)],
                "phrases": phrases(&t.notes).into_iter().map(|(s, e, text, _)| json!([s, e, text])).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "kind": "vocal", "name": song.name, "duration": song.duration, "tempos": song.tempos, "tracks": tracks,
        "hint": "スケッチでは assets.vocal() で歌詞・母音・音の高さを時刻で引ける。import_vocal で歌詞をクリップにできる",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uf(notes: &[(i64, i64, &str, &str)]) -> Value {
        json!({ "project": { "name": "s", "tempos": [{ "tickPosition": 0, "bpm": 120 }, { "tickPosition": 960, "bpm": 60 }], "tracks": [{
            "name": "v",
            "notes": notes.iter().map(|n| json!({ "key": 60, "tickOn": n.0, "tickOff": n.1, "lyric": n.2, "phoneme": n.3 })).collect::<Vec<_>>(),
            "pitch": { "ticks": [0, 480, 960], "values": [0.5, null, -1.0], "isAbsolute": false },
        }] } })
    }

    #[test]
    fn seconds_follow_tempo_changes() {
        let s = song(&uf(&[(0, 480, "か", ""), (960, 1440, "き", "")]), 0.3);
        let n = &s.tracks[0].notes;
        assert_eq!((n[0].start, n[0].end, n[1].start, n[1].end), (0.0, 0.5, 1.0, 2.0));
        assert_eq!(s.tempos, vec![(0.0, 120.0), (1.0, 60.0)]);
        assert_eq!(s.tracks[0].pitch, vec![(0.0, 60.5), (0.5, 60.0), (1.0, 59.0)]);
    }

    #[test]
    fn slurs_rests_and_phrases() {
        let s = song(&uf(&[(0, 120, "a ら", ""), (120, 240, "-", ""), (240, 300, "ー", ""), (300, 310, "R", ""), (310, 400, "ん", ""), (960, 1000, "+", "")]), 0.3);
        let n = &s.tracks[0].notes;
        let got: Vec<_> = n.iter().map(|n| (n.lyric.as_str(), n.slur, n.vowel.as_str(), n.phrase)).collect();
        assert_eq!(got, vec![("ら", false, "a", 0), ("", true, "a", 0), ("ー", true, "a", 0), ("ん", false, "N", 1), ("", false, "", 2)]);
        let syl = syllables(n);
        assert_eq!((syl[0].text.as_str(), syl[0].end), ("らー", n[2].end));
    }

    #[test]
    fn vowels() {
        for (ph, ly, want) in [("", "キャ", "a"), ("", "しょ", "o"), ("k a", "x", "a"), ("4 M", "る", "u"), ("N\\", "ん", "N"), ("", "shi", "i"), ("", "love", ""), ("", "はっ", "a"), ("", "n", "N")] {
            assert_eq!(vowel_of(ph, ly), want, "{ph} {ly}");
        }
    }

    #[test]
    fn joins_words() {
        assert_eq!(join(["き", "み", "と", "love", "you"].into_iter()), "きみとlove you");
    }

    #[test]
    fn frames_stay_inside_the_work() {
        let c = place(vec![(0.0, 0.5, json!({})), (0.5, 0.501, json!({})), (9.0, 12.0, json!({})), (20.0, 21.0, json!({}))], 30.0, -0.1, 300);
        let got: Vec<_> = c.iter().map(|c| (c["start"].as_i64().unwrap(), c["end"].as_i64().unwrap())).collect();
        assert_eq!(got, vec![(0, 12), (12, 13), (267, 300)]);
    }
}
