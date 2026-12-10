//! マーカー・拍・イベント・クリップのタイミングを、AE 用の JSX と Blender 用の Python にする。
//! スクリプトの本体は resources/timing/ にあり、ここでは渡すデータだけを作る。
//! 時刻はどれも、書き出す範囲の先頭を0としたフレーム。秒で決まるもの(イベントと拍)は、
//! その時刻を過ぎて最初に描くフレームに置く(スケッチの絵が反応するのと同じフレームになる)。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::workspace::{self, Project};

/// hit が0に戻るまでの秒数(ランタイムの midi.envelope の decay の既定と同じ)
const DECAY: f64 = 0.25;

/// 一緒に書き出した映像(スクリプトのあるフォルダからの相対パス)
pub struct Footage {
    pub path: String,
    pub sequence: bool,
    /// "straight"・"premultiplied"・"none"
    pub alpha: String,
    /// 作品より下げて書き出せるので、作品の fps とは別に持つ
    pub fps: [u32; 2],
}

/// 書くだけになったスクリプト。書き出しの開始時に作り、終わってから書く(途中で作品を直しても映像とずれない)
pub struct Scripts {
    ae: String,
    blender: String,
}

impl Scripts {
    /// <base>_ae.jsx と <base>_blender.py を書く
    pub fn write(&self, dir: &Path, base: &str) -> Result<Vec<PathBuf>, String> {
        let files = [(dir.join(format!("{base}_ae.jsx")), &self.ae), (dir.join(format!("{base}_blender.py")), &self.blender)];
        for (f, text) in &files {
            std::fs::write(f, text).map_err(|e| format!("{}: {e}", f.display()))?;
        }
        Ok(files.into_iter().map(|(f, _)| f).collect())
    }
}

struct Hit {
    frame: i64,
    velocity: f64,
}

pub fn scripts(dir: &Path, work: &str, p: &Project, from: u64, to: u64, size: (u32, u32), footage: Option<Footage>) -> Result<Scripts, String> {
    let d = data(dir, work, p, from, to, size, footage)?;
    let js = ascii(&d.to_string());
    let py = Value::String(d.to_string()).to_string();
    Ok(Scripts {
        ae: include_str!("../resources/timing/ae.jsx").replace("__DATA__", &js),
        blender: include_str!("../resources/timing/blender.py").replace("__DATA__", &py),
    })
}

/// スクリプトだけを renders/ に書く
pub fn export(ws: &Path, work: &str, from: Option<u64>, to: Option<u64>) -> Result<Vec<PathBuf>, String> {
    let dir = workspace::work_dir(ws, work).ok_or("作品がない")?;
    let p = workspace::read_project(&dir)?;
    let (from, to) = (from.unwrap_or(0), to.unwrap_or(p.duration).min(p.duration));
    if to <= from {
        return Err("書き出し範囲が空".into());
    }
    let s = scripts(&dir, work, &p, from, to, (p.width, p.height), None)?;
    let renders = dir.join("renders");
    std::fs::create_dir_all(&renders).map_err(|e| e.to_string())?;
    let name = format!("{work}_{}_{}_timing", workspace::local_stamp(), workspace::content_hash(&dir));
    s.write(&renders, &name)
}

fn data(dir: &Path, work: &str, p: &Project, from: u64, to: u64, size: (u32, u32), footage: Option<Footage>) -> Result<Value, String> {
    let fps = p.fps_f64();
    let (a, b) = (from as i64, to as i64);
    // 範囲にかかる区間を、範囲の中に切り詰める
    let cut = |s: i64, e: i64| (s < b && e > a).then(|| (s.max(a) - a, e.min(b) - s.max(a)));

    let mut ms: Vec<(i64, Option<i64>, String)> = p.rest.get("markers").and_then(Value::as_array).into_iter().flatten().filter_map(|m| Some((m["start"].as_i64()?, m["end"].as_i64(), m["name"].as_str()?.to_string()))).collect();
    ms.sort_by_key(|m| m.0);
    let markers: Vec<Value> = ms
        .iter()
        .enumerate()
        .filter_map(|(i, (s, e, name))| {
            // 終わりがなければ次のマーカーか尺の終わりまで(ランタイムの makeMarkers と同じ)
            let end = e.or(ms.get(i + 1).map(|m| m.0)).unwrap_or(p.duration as i64);
            cut(*s, end).map(|(f, d)| json!([f, d, name]))
        })
        .collect();

    let mut hits = vec![];
    if let Some(bpm) = p.rest.get("bpm").and_then(Value::as_f64).filter(|v| *v > 0.0) {
        let offset = p.rest.get("beatOffset").and_then(Value::as_f64).unwrap_or(0.0);
        let step = 60.0 / bpm * fps;
        let first = ((a as f64 - offset) / step).ceil() as i64;
        let beats: Vec<(i64, Hit)> = (first..).map(|n| (n, Hit { frame: shown_at(offset + n as f64 * step), velocity: 1.0 })).take_while(|(_, h)| h.frame < b).filter(|(_, h)| h.frame >= a).collect();
        let labels = beats.iter().map(|(n, _)| n.to_string()).collect();
        push_hits(&mut hits, "beat", beats.into_iter().map(|(_, h)| h).collect(), labels, a, fps);
    }
    for (name, src) in p.rest.get("eventMap").and_then(Value::as_object).into_iter().flatten() {
        let list: Vec<Hit> = event_times(dir, name, src)?.into_iter().map(|(t, velocity)| Hit { frame: shown_at(t * fps), velocity }).filter(|h| (a..b).contains(&h.frame)).collect();
        let labels = list.iter().map(|_| name.clone()).collect();
        push_hits(&mut hits, name, list, labels, a, fps);
    }

    let mut clips = vec![];
    for l in &p.layers {
        for (track, items) in l.rest.get("tracks").and_then(Value::as_object).into_iter().flatten() {
            let mut cs: Vec<(i64, i64, String)> = items.as_object().into_iter().flatten().filter_map(|(id, c)| Some((c["start"].as_i64()?, c["end"].as_i64()?, clip_label(id, &c["value"])))).collect();
            cs.sort_by_key(|c| c.0);
            let marks: Vec<(i64, i64, &str)> = cs.iter().filter_map(|(s, e, label)| cut(*s, *e).map(|(f, d)| (f, d, label.as_str()))).collect();
            if marks.is_empty() {
                continue;
            }
            // index: クリップがある間はその番号(重なっていれば後に始まったほう)、どれもないところは -1
            let mut edges: Vec<i64> = std::iter::once(0).chain(marks.iter().flat_map(|m| [m.0, m.0 + m.1])).collect();
            edges.sort();
            edges.dedup();
            let index: Vec<(i64, i64)> = edges.into_iter().map(|f| (f, marks.iter().rposition(|m| m.0 <= f && f < m.0 + m.1).map_or(-1, |i| i as i64))).fold(vec![], |mut v: Vec<(i64, i64)>, k| {
                if v.last().is_none_or(|l| l.1 != k.1) {
                    v.push(k);
                }
                v
            });
            clips.push(json!({ "name": format!("{} {track}", l.id), "marks": marks, "index": index }));
        }
    }

    Ok(json!({
        "name": work,
        "width": size.0,
        "height": size.1,
        "fps": p.fps,
        "frames": to - from,
        "markers": markers,
        "hits": hits,
        "clips": clips,
        "footage": footage.map(|f| json!({ "path": f.path, "sequence": f.sequence, "alpha": f.alpha, "fps": f.fps })),
    }))
}

/// 時刻(小数のフレーム)を過ぎて最初に描くフレーム
fn shown_at(frame: f64) -> i64 {
    (frame - 1e-6).ceil() as i64
}

/// 同じフレームのキーは後のものに置き換える
fn put<T>(keys: &mut Vec<(i64, T)>, frame: i64, v: T) {
    match keys.last_mut() {
        Some(k) if k.0 == frame => k.1 = v,
        _ => keys.push((frame, v)),
    }
}

/// 起きた時刻の列から、目印・hit(減衰する曲線)・count(回数)を作る。1つもなければ入れない
fn push_hits(out: &mut Vec<Value>, name: &str, list: Vec<Hit>, labels: Vec<String>, origin: i64, fps: f64) {
    // 同じフレームに重なったもの(和音など)は、強いほうにまとめる
    let mut hs: Vec<(i64, f64, String, i64)> = vec![];
    for (i, (h, label)) in list.into_iter().zip(labels).enumerate() {
        let (f, n) = (h.frame - origin, i as i64 + 1);
        match hs.last_mut() {
            Some(x) if x.0 == f => (x.1, x.3) = (x.1.max(h.velocity), n),
            _ => hs.push((f, h.velocity, label, n)),
        }
    }
    if hs.is_empty() {
        return;
    }
    let decay = ((DECAY * fps).round() as i64).max(1);
    let round = |v: f64| (v * 10000.0).round() / 10000.0;
    let mut hit: Vec<(i64, f64)> = vec![(0, 0.0)];
    let mut count: Vec<(i64, i64)> = vec![(0, 0)];
    for (i, (f, v, _, n)) in hs.iter().enumerate() {
        put(&mut hit, *f, round(*v));
        put(&mut count, *f, *n);
        // 次が来る1フレーム前まで下がり、そこから跳ね上がる
        let before_next = hs.get(i + 1).map(|h| h.0 - 1).unwrap_or(i64::MAX);
        if before_next > *f {
            let end = before_next.min(f + decay);
            put(&mut hit, end, round(v * (1.0 - (end - f) as f64 / decay as f64)));
            if before_next != i64::MAX && before_next > end {
                put(&mut hit, before_next, 0.0);
            }
        }
    }
    // 最初の1回が来るまでは0のまま
    if hs[0].0 > 1 {
        hit.insert(1, (hs[0].0 - 1, 0.0));
    }
    let marks: Vec<Value> = hs.iter().map(|(f, _, label, _)| json!([f, label])).collect();
    out.push(json!({ "name": name, "marks": marks, "hit": hit, "count": count }));
}

/// eventMap の1項目の(秒, 強さ)。ランタイムの Events.load と同じ引き方
fn event_times(dir: &Path, name: &str, src: &Value) -> Result<Vec<(f64, f64)>, String> {
    if let Some(ts) = src["times"].as_array() {
        let mut v: Vec<f64> = ts.iter().filter_map(Value::as_f64).collect();
        v.sort_by(f64::total_cmp);
        return Ok(v.into_iter().map(|t| (t, 1.0)).collect());
    }
    let Some(rel) = src["midi"].as_str() else { return Ok(vec![]) };
    let file = workspace::safe_rel(dir, rel.trim_start_matches("./")).ok_or(format!("eventMap の {name}: 作品の外は読めない"))?;
    let midi = crate::midi::parse(&file).map_err(|e| format!("eventMap の {name}: {e}"))?;
    let offset = src["offset"].as_f64().unwrap_or(0.0);
    let pitches: Option<Vec<i64>> = match &src["note"] {
        Value::Array(a) => Some(a.iter().filter_map(Value::as_i64).collect()),
        v => v.as_i64().map(|n| vec![n]),
    };
    let channel = src["channel"].as_i64();
    let track = match &src["track"] {
        Value::String(s) => Some(midi.track_names.iter().position(|t| t == s).map_or(-1, |i| i as i64)),
        v => v.as_i64(),
    };
    Ok(midi
        .notes
        .iter()
        .filter(|n| pitches.as_ref().is_none_or(|p| p.contains(&(n.pitch as i64))) && channel.is_none_or(|c| c == n.channel as i64) && track.is_none_or(|t| t == n.track as i64))
        .map(|n| (n.start + offset, n.velocity as f64))
        .collect())
}

/// クリップの見出し: text があればそれ、なければ最初の文字列の値(色は除く)、どちらもなければ id
fn clip_label(id: &str, value: &Value) -> String {
    let plain = |v: &Value| v.as_str().or(v["value"].as_str()).filter(|s| !s.is_empty() && !s.starts_with('#')).map(str::to_string);
    plain(&value["text"]).or_else(|| value.as_object().into_iter().flatten().find_map(|(_, v)| plain(v))).unwrap_or_else(|| id.to_string())
}

/// ASCII の外の文字を \uXXXX にする(JSX は読む側の文字コードに左右されるため)
fn ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut buf = [0u16; 2];
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            for u in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(frames: &[i64]) -> Value {
        let mut out = vec![];
        let list = frames.iter().map(|&frame| Hit { frame, velocity: 1.0 }).collect();
        push_hits(&mut out, "e", list, frames.iter().map(|_| "e".into()).collect(), 0, 40.0);
        out.remove(0)
    }

    #[test]
    fn hit_curve_stays_zero_then_decays() {
        let h = hits(&[20, 25, 100]);
        // 40fps の 0.25秒は10フレーム。25 の手前では 1 - 4/10 まで下がったところで次が来る
        assert_eq!(h["hit"], json!([[0, 0.0], [19, 0.0], [20, 1.0], [24, 0.6], [25, 1.0], [35, 0.0], [99, 0.0], [100, 1.0], [110, 0.0]]));
        assert_eq!(h["count"], json!([[0, 0], [20, 1], [25, 2], [100, 3]]));
    }

    #[test]
    fn same_and_adjacent_frames() {
        let h = hits(&[0, 0, 1]);
        assert_eq!(h["hit"], json!([[0, 1.0], [1, 1.0], [11, 0.0]]));
        assert_eq!(h["count"], json!([[0, 2], [1, 3]]));
    }

    #[test]
    fn event_lands_on_first_frame_that_shows_it() {
        assert_eq!(shown_at(36.0), 36);
        assert_eq!(shown_at(1.2 * 30.0), 36);
        assert_eq!(shown_at(36.2), 37);
    }

    #[test]
    fn jsx_text_is_ascii() {
        assert_eq!(ascii("あ𠮷\"a"), "\\u3042\\ud842\\udfb7\"a");
    }
}
