//! 書き出し。スケッチ用と同じ起動引数・別のWebView2環境の非表示ウィンドウで1フレームずつ描く。
//! MP4はWebView内のWebCodecs + Mediabunnyが作ったバイト列をそのまま書く。
//! 連番PNG・連番EXRは共有メモリで受け取ったRGBAをRust側で変換して書く。
//! 一時ファイル(.part)に書き、終わったら名前を変える。

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::core::{Core, SKETCH_ARGS};
use crate::formats::{self, Plan, Route};
use crate::{workspace, wv2};

#[derive(Clone, Debug, Default, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOptions {
    pub work: String,
    /// formats::FILE_FORMATS のどれか。ほかに、画像をメモリで返す "frames"・"sheet"
    pub format: String,
    /// コーデックや種類。mp4: h264・h265・av1、webm: vp9・av1、prores: 4444・4444xq・422hq・422・422lt・422proxy、dnxhr: hqx・444・hq・sq・lb
    #[serde(default)]
    pub codec: Option<String>,
    /// 画質 "low"・"medium"・"high"(既定)・"max"
    #[serde(default)]
    pub quality: Option<String>,
    /// 映像のビットレート(Mbps)。quality の代わりに指定する
    #[serde(default)]
    pub bitrate: Option<f64>,
    /// 出力のフレームレート(作品以下)
    #[serde(default)]
    pub fps: Option<f64>,
    /// 描いたあとで縮める倍率(0.05〜1)
    #[serde(default)]
    pub scale: Option<f64>,
    /// gif・webp・apng を繰り返すか(既定 true)
    #[serde(default)]
    pub repeat: Option<bool>,
    /// gif の色の減らし方 "diffusion"(既定)・"ordered"・"none"
    #[serde(default)]
    pub dither: Option<String>,
    /// false で動画に音声を入れない
    #[serde(default)]
    pub audio: Option<bool>,
    /// from の1フレームだけを、フォルダではなく1つのファイルに書く(連番の形式だけ)
    #[serde(default)]
    pub still: bool,
    pub from: Option<u64>,
    pub to: Option<u64>,
    /// 連番PNGで描く順番。"forward"(既定)・"reverse"・"shuffle"。決定性の確認用
    #[serde(default)]
    pub order: Option<String>,
    /// format "frames": 描くフレームの一覧。結果はJPEGでメモリに返す(MCPの render_frames)
    #[serde(default)]
    pub frames: Option<Vec<u64>>,
    /// format "sheet": [from, to) から等間隔に何枚並べるか(MCPの render_contact_sheet)
    #[serde(default)]
    pub count: Option<u32>,
    /// frames・sheet の画像の長辺(既定1024)
    #[serde(default)]
    pub max_size: Option<u32>,
    /// 出力の大きさ。省略すると project.json の width・height(16:9 と 9:16 などを同じ作品から書き出す)
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// 色深度。使える値は形式で違う(formats.rs)
    #[serde(default)]
    pub depth: Option<u8>,
    /// アルファ "straight"・"premultiplied"・"none"(黒の上に重ねて不透明にする)。使える値と既定は形式で違う
    #[serde(default)]
    pub alpha: Option<String>,
    /// EXR の値。"linear"(既定。sRGB からリニアに直す)か "srgb"(作品の値のまま)
    #[serde(default)]
    pub transfer: Option<String>,
    /// AE・Blender 用のタイミングデータのスクリプトも、映像の隣に書く
    #[serde(default)]
    pub timing: bool,
    /// モーションブラー。1フレームの中で samples 回描いて平均する。shutter は1フレームに対する開いている割合(0.5で180度)
    #[serde(default)]
    pub motion_blur: Option<MotionBlur>,
    /// 音声を目標のラウドネスに合わせる
    #[serde(default)]
    pub loudness: Option<LoudnessTarget>,
    /// ファイル名の末尾に付ける名前(複数仕様の書き出しで区別する。英数字・-・_)
    #[serde(default)]
    pub name: Option<String>,
    /// frames の画像の形式 "jpeg"(既定)か "png"(差分を取るときなど、劣化させたくないとき)
    #[serde(default)]
    pub image_format: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MotionBlur {
    pub samples: u32,
    #[serde(default = "half")]
    pub shutter: f64,
}

fn half() -> f64 {
    0.5
}

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoudnessTarget {
    /// 目標の統合ラウドネス(LUFS)。配信向けは -14 が多い
    pub lufs: f64,
    /// トゥルーピークの上限(dBTP)。既定 -1
    #[serde(default = "minus_one")]
    pub true_peak: f64,
}

fn minus_one() -> f64 {
    -1.0
}

/// 書き出しの結果。frames・sheet は画像(フレーム番号とJPEG)、mp4・png はファイルの場所
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub ok: bool,
    pub error: Option<String>,
    pub path: Option<PathBuf>,
    pub images: Vec<(i64, Vec<u8>)>,
    pub elapsed: f64,
    /// 描いたWebViewのラベル(ログの出どころ)。そのジョブのエラーだけを返すのに使う
    pub label: String,
    /// 音声を正規化したときの前後の値
    pub loudness: Option<crate::audio::Normalized>,
    /// 一緒に書いたタイミングデータのスクリプト
    pub timing: Vec<PathBuf>,
}

pub struct Job {
    pub id: String,
    pub label: String,
    pub plan: Plan,
    pub part: PathBuf,
    pub out: PathBuf,
    /// H.264 の MP4: ページが作ったバイト列の書き込み先
    pub file: Option<File>,
    pub still: bool,
    /// EXR の値がリニアか
    pub linear: bool,
    pub timing: Option<crate::timing::Scripts>,
    pub total: u64,
    pub loudness_target: Option<LoudnessTarget>,
    pub loudness: Option<crate::audio::Normalized>,
    pub shared: Option<(usize, usize)>,
    pub pending: Arc<AtomicUsize>,
    /// 連番の変換か書き込みで最初に起きたエラー(ディスクの空きがないなど)
    pub write_error: Arc<Mutex<Option<String>>>,
    pub started: Instant,
    /// frames・sheet で受け取った画像
    pub images: Vec<(i64, Vec<u8>)>,
    /// 起動した ffmpeg と、渡した音声の一時ファイル。遅いエンコーダーに書き込む間ほかのジョブの操作を止めないよう、別に施錠する
    pub encoder: Arc<Mutex<Option<crate::ffmpeg::Encoder>>>,
    pub audio_tmp: Option<PathBuf>,
    /// 終わったら結果を渡す相手(MCPのツールやキューが待つ)
    pub waiters: Vec<tokio::sync::oneshot::Sender<Outcome>>,
}

/// 書き出しを始め、終わるまで待つ(MCPと sb render から使う)
pub async fn run(core: &Arc<Core>, opt: ExportOptions) -> Outcome {
    let (tx, rx) = tokio::sync::oneshot::channel();
    if let Err(e) = start_with(core, opt, Some(tx)) {
        return Outcome { ok: false, error: Some(e), ..Default::default() };
    }
    rx.await.unwrap_or(Outcome { ok: false, error: Some("書き出しが途中で終わった".into()), ..Default::default() })
}

/// frames・sheet の画像を受け取る
pub fn image(core: &Arc<Core>, id: &str, index: i64, jpeg: Vec<u8>) -> Result<(), String> {
    let mut jobs = core.jobs.lock().unwrap();
    let j = jobs.get_mut(id).ok_or("no job")?;
    j.images.push((index, jpeg));
    Ok(())
}

pub fn start(core: &Arc<Core>, opt: ExportOptions) -> Result<Value, String> {
    start_with(core, opt, None)
}

/// 書き出しの設定を確かめる(キューに積む前に、間違いをその場で返すため)
pub fn check(core: &Arc<Core>, opt: &ExportOptions) -> Result<(), String> {
    let dir = workspace::work_dir(&core.ws, &opt.work).ok_or(format!("作品 {} がない", opt.work))?;
    let p = workspace::read_project(&dir)?;
    let (from, to) = range(opt, &p)?;
    formats::plan(opt, &p, from, to).map(|_| ())
}

fn range(opt: &ExportOptions, p: &workspace::Project) -> Result<(u64, u64), String> {
    let from = opt.from.unwrap_or(0);
    let to = if opt.still { from + 1 } else { opt.to.unwrap_or(p.duration) }.min(p.duration);
    if to <= from {
        return Err("書き出し範囲が空".into());
    }
    Ok((from, to))
}

/// waiter には終わったら結果を渡す(すぐ終わる書き出しでも取りこぼさないよう、始める前に受け取る)
pub fn start_with(core: &Arc<Core>, opt: ExportOptions, waiter: Option<tokio::sync::oneshot::Sender<Outcome>>) -> Result<Value, String> {
    let dir = workspace::work_dir(&core.ws, &opt.work).ok_or("作品がない")?;
    let p = workspace::read_project(&dir)?;
    let (from, to) = range(&opt, &p)?;
    let plan = formats::plan(&opt, &p, from, to)?;
    let sounding = plan.sound && crate::audio::has_audio(&dir, &p);
    if plan.route == Route::Audio && !sounding {
        return Err("この作品には音声がない".into());
    }
    let renders = dir.join("renders");
    std::fs::create_dir_all(&renders).map_err(|e| e.to_string())?;
    // 作品名_日時_内容ハッシュ(git導入まではコミットIDの代わり)
    let mut base = format!("{}_{}_{}", opt.work, workspace::local_stamp(), workspace::content_hash(&dir));
    if let Some(n) = opt.name.as_deref().filter(|n| !n.is_empty()) {
        if !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err("name は英数字・-・_ だけ".into());
        }
        base.push('_');
        base.push_str(n);
    }
    // 静止画は、どのフレームかも名前に入れる
    if opt.still {
        base.push_str(&format!("_f{from:06}"));
    }
    // 同じ秒に同じ作品を書き出すと名前がぶつかるので、あれば番号を付ける(上書きしない)
    let names: Vec<String> = std::fs::read_dir(&renders).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
    let taken = |b: &str| names.iter().any(|n| n.strip_prefix(b).is_some_and(|r| r.is_empty() || r.starts_with(['.', '_'])));
    if taken(&base) {
        let mut n = 2;
        while taken(&format!("{base}-{n}")) {
            n += 1;
        }
        base = format!("{base}-{n}");
    }
    // 連番の最初の番号。フレームレートを下げたときは作品のフレーム番号と合わないので、0から数える
    let renumber = plan.fps != p.fps;
    let first = if renumber { 0 } else { from };
    // 画像をメモリで返すものはファイルを作らない
    let (out, part) = match plan.route {
        Route::Memory => (PathBuf::new(), PathBuf::new()),
        _ if plan.sequence && !opt.still => (renders.join(&base), renders.join(format!("{base}.part"))),
        _ => (renders.join(format!("{base}.{}", plan.ext)), renders.join(format!("{base}.{}.part", plan.ext))),
    };
    let timing = if opt.timing && plan.route != Route::Memory {
        let name = out.file_name().unwrap_or_default().to_string_lossy().to_string();
        let footage = (plan.route != Route::Audio && !opt.still).then(|| crate::timing::Footage {
            path: if plan.sequence { format!("{name}/frame_{first:06}.{}", plan.ext) } else { name },
            sequence: plan.sequence,
            alpha: plan.alpha.clone(),
            fps: plan.fps,
        });
        Some(crate::timing::scripts(&dir, &opt.work, &p, from, to, plan.size, footage)?)
    } else {
        None
    };
    let mut extra_q = String::new();
    if plan.format == "exr" {
        extra_q = format!("&transfer={}", opt.transfer.as_deref().unwrap_or("linear"));
    }
    if opt.format == "frames" {
        let fr = opt.frames.clone().unwrap_or_default();
        if fr.is_empty() || fr.len() > 64 {
            return Err("frames は1〜64個".into());
        }
        if let Some(bad) = fr.iter().find(|&&f| f >= p.duration) {
            return Err(format!("フレーム {bad} は尺({})の外", p.duration));
        }
        extra_q = format!("&frames={}", fr.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(","));
    }
    if opt.format == "sheet" {
        extra_q = format!("&count={}", opt.count.unwrap_or(12).clamp(1, 64));
    }
    if plan.route == Route::Memory {
        extra_q.push_str(&format!("&maxSize={}", opt.max_size.unwrap_or(1024).clamp(64, 4096)));
        if opt.image_format.as_deref() == Some("png") {
            extra_q.push_str("&img=png");
        }
    }
    if renumber {
        extra_q.push_str(&format!("&fpsn={}&fpsd={}", plan.fps[0], plan.fps[1]));
    }
    if plan.route == Route::Page {
        extra_q.push_str(&format!("&bitrate={:.0}", plan.video_bitrate()));
        if !sounding {
            extra_q.push_str("&audio=0");
        }
    }
    let id = format!("job{}", core.next_id());
    let label = format!("export-{id}");
    core.last_render.lock().unwrap().insert(opt.work.clone(), label.clone());
    // 音声をミックスして一時ファイルにし、ffmpeg に渡す(H.264 の MP4 は、ページが取りに来る)
    let mut loudness = None;
    let mut audio_tmp = None;
    if sounding && matches!(plan.route, Route::Pipe | Route::Audio) {
        let mut pcm = crate::audio::mixdown(&dir, &p, 48000, from, to)?;
        if let Some(t) = opt.loudness {
            let r = crate::audio::normalize_loudness(&mut pcm, 48000, t.lufs, t.true_peak)?;
            core.log("export", "info", format!("音量: {:.1} LUFS / {:.1} dBTP → {:.1} LUFS / {:.1} dBTP(ゲイン {:+.1} dB)", r.before.lufs, r.before.true_peak_db, r.after.lufs, r.after.true_peak_db, r.gain_db), json!({ "id": id }));
            loudness = Some(r);
        }
        let f = renders.join(format!("{base}.audio.part"));
        std::fs::write(&f, pcm.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).map_err(|e| e.to_string())?;
        audio_tmp = Some(f);
    }
    let mut file = None;
    let prepared = match plan.route {
        _ if plan.sequence => std::fs::create_dir_all(&part).map_err(|e| e.to_string()),
        Route::Page => File::create(&part).map(|f| file = Some(f)).map_err(|e| e.to_string()),
        _ => Ok(()),
    };
    let encoder = prepared.and_then(|_| matches!(plan.route, Route::Pipe | Route::Audio).then(|| plan.encoder(&part, audio_tmp.as_deref(), first)).transpose());
    let encoder = match encoder {
        Ok(e) => e,
        Err(e) => {
            if let Some(f) = &audio_tmp {
                let _ = std::fs::remove_file(f);
            }
            let _ = std::fs::remove_dir(&part);
            return Err(e);
        }
    };
    let route = match plan.route {
        Route::Native | Route::Pipe => "raw",
        Route::Page => "page",
        _ => "memory",
    };
    let mut extra = format!(
        "&job={id}&format={}&route={route}&from={from}&to={to}&order={}&w={}&h={}&depth={}&alpha={}{extra_q}",
        opt.format,
        opt.order.as_deref().unwrap_or("forward"),
        plan.size.0,
        plan.size.1,
        plan.page_depth,
        plan.page_alpha()
    );
    if let Some(m) = opt.motion_blur.filter(|m| m.samples > 1) {
        extra.push_str(&format!("&mbs={}&mbsh={}", m.samples, m.shutter));
    }
    let url = core.host_url(&label, &opt.work, "export", &extra);
    let total = plan.total;
    let audio_only = plan.route == Route::Audio;
    core.jobs.lock().unwrap().insert(
        id.clone(),
        Job {
            id: id.clone(),
            label: label.clone(),
            part,
            out,
            file,
            still: opt.still,
            linear: opt.transfer.as_deref() != Some("srgb"),
            timing,
            total,
            plan,
            loudness_target: opt.loudness,
            loudness,
            shared: None,
            pending: Arc::new(AtomicUsize::new(0)),
            write_error: Arc::new(Mutex::new(None)),
            started: Instant::now(),
            images: vec![],
            waiters: waiter.into_iter().collect(),
            encoder: Arc::new(Mutex::new(encoder)),
            audio_tmp,
        },
    );
    core.log("export", "info", if audio_only { format!("書き出し開始 {id} ({})", opt.format) } else { format!("書き出し開始 {id} ({}、{total} フレーム)", opt.format) }, json!({ "id": id }));
    if audio_only {
        // 描くものがないのでウィンドウは作らない。ffmpeg が書き終えるのを待つだけ
        let (core, id2) = (core.clone(), id.clone());
        std::thread::spawn(move || finish(&core, &id2, true, ""));
        return Ok(json!({ "id": id, "total": total }));
    }
    // visible(false) のウィンドウはページからは表示中に見え、間引かれない(フェーズ0)。
    // プレビューと環境を共有すると遅くなる回があったので、データフォルダを分ける。
    let built = WebviewWindowBuilder::new(&core.app, &label, WebviewUrl::External(url))
        .title(format!("export {id}"))
        .data_directory(core.data.join("webview").join("export"))
        .additional_browser_args(SKETCH_ARGS)
        .inner_size(640.0, 360.0)
        .visible(false)
        .build();
    if let Err(e) = built {
        // 起動した ffmpeg と一時ファイルを残さない
        let e = e.to_string();
        finish(core, &id, false, &e);
        return Err(e);
    }
    Ok(json!({ "id": id, "total": total }))
}

/// 連番PNG用の共有メモリを作ってページへ渡す(ページが準備できたと知らせてから呼ぶ)。
pub fn post_buffer(core: &Arc<Core>, id: &str) -> Result<(), String> {
    let (label, size, w, h) = {
        let jobs = core.jobs.lock().unwrap();
        let j = jobs.get(id).ok_or("no job")?;
        let (w, h) = j.plan.size;
        (j.label.clone(), w as usize * h as usize * j.plan.page_depth as usize / 2, w, h)
    };
    let wv = core.app.get_webview(&label).ok_or("no export webview")?;
    let (tx, rx) = std::sync::mpsc::channel();
    let key = id.to_string();
    wv.with_webview(move |pw| {
        let r = wv2::core(&pw).and_then(|c| {
            wv2::post_shared_buffer(&pw.environment(), &c, &key, size as u64, &format!(r#"{{"width":{w},"height":{h}}}"#))
        });
        let _ = tx.send(r.map_err(|e| e.to_string()));
    })
    .map_err(|e| e.to_string())?;
    let ptr = rx.recv_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())??;
    if let Some(j) = core.jobs.lock().unwrap().get_mut(id) {
        j.shared = Some((ptr, size));
    }
    Ok(())
}

pub fn write(core: &Arc<Core>, id: &str, pos: u64, data: &[u8]) -> Result<(), String> {
    let mut jobs = core.jobs.lock().unwrap();
    let j = jobs.get_mut(id).ok_or("no job")?;
    let f = j.file.as_mut().ok_or("no file")?;
    f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
    f.write_all(data).map_err(|e| e.to_string())
}

/// 同時に変換してよい連番のフレーム数。4K の EXR は1枚で百MBを超えるので、際限なく溜めない
fn max_pending() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8)
}

/// 共有メモリのフレームを写してから、PNG・EXR への変換を別スレッドで行う。写し終えた時点で応答するので、
/// ページはすぐ次のフレームを書ける。
pub fn frame(core: &Arc<Core>, id: &str, index: u64) -> Result<(), String> {
    // ffmpeg で書く形式: 順番どおりに届くので、そのまま流す(16bit はページがリトルエンディアンで書き、ffmpeg も rgba64le で受ける)
    let pipe = {
        let jobs = core.jobs.lock().unwrap();
        let j = jobs.get(id).ok_or("no job")?;
        (j.plan.route == Route::Pipe).then(|| (j.shared, j.encoder.clone()))
    };
    if let Some((shared, encoder)) = pipe {
        let (ptr, size) = shared.ok_or("no shared buffer")?;
        let frame = unsafe { std::slice::from_raw_parts(ptr as *const u8, size) };
        return encoder.lock().unwrap().as_mut().ok_or("ffmpeg が動いていない")?.write(frame);
    }
    let (ptr, size, spec, path, pending, error) = {
        let jobs = core.jobs.lock().unwrap();
        let j = jobs.get(id).ok_or("no job")?;
        let (ptr, size) = j.shared.ok_or("no shared buffer")?;
        let spec = FrameSpec { width: j.plan.size.0, height: j.plan.size.1, depth: j.plan.page_depth, fps: j.plan.fps, linear: j.linear };
        (ptr, size, spec, j.part.join(format!("frame_{index:06}.{}", j.plan.ext)), j.pending.clone(), j.write_error.clone())
    };
    while pending.load(Ordering::SeqCst) >= max_pending() {
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(e) = error.lock().unwrap().clone() {
        return Err(e);
    }
    let mut rgba = unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec();
    pending.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        let r = if path.extension().is_some_and(|e| e == "exr") {
            write_exr(&path, &spec, &rgba)
        } else {
            // 16bit: ページはリトルエンディアンで書く。PNGはビッグエンディアン
            if spec.depth == 16 {
                for px in rgba.chunks_exact_mut(2) {
                    px.swap(0, 1);
                }
            }
            write_png(&path, spec.width, spec.height, spec.depth, &rgba)
        };
        if let Err(e) = r {
            error.lock().unwrap().get_or_insert(format!("フレーム {index} を書けない: {e}"));
        }
        pending.fetch_sub(1, Ordering::SeqCst);
    });
    Ok(())
}

struct FrameSpec {
    width: u32,
    height: u32,
    depth: u8,
    fps: [u32; 2],
    linear: bool,
}

/// RGBA の浮動小数(depth 16 は半精度、32 は単精度。リトルエンディアン)を EXR にする。
/// 圧縮は可逆の ZIP(16行単位)。読む側のソフトがどれも対応している
fn write_exr(path: &Path, s: &FrameSpec, rgba: &[u8]) -> Result<(), String> {
    use exr::prelude::*;
    let channel = |i: usize| {
        if s.depth == 32 {
            FlatSamples::F32(rgba.chunks_exact(16).map(|p| f32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap())).collect())
        } else {
            FlatSamples::F16(rgba.chunks_exact(8).map(|p| f16::from_le_bytes([p[i * 2], p[i * 2 + 1]])).collect())
        }
    };
    let channels = ["R", "G", "B", "A"].into_iter().enumerate().map(|(i, name)| AnyChannel::new(name, channel(i))).collect();
    let mut attributes = LayerAttributes { software_name: Some("Sketchbench".into()), frames_per_second: Some((s.fps[0] as i32, s.fps[1])), ..Default::default() };
    if !s.linear {
        attributes.comments = Some("sRGB transfer (not linear)".into());
    }
    let encoding = Encoding { compression: Compression::ZIP16, blocks: Blocks::ScanLines, line_order: LineOrder::Increasing };
    let mut image = Image::from_layer(Layer::new((s.width as usize, s.height as usize), attributes, encoding, AnyChannels::sort(channels)));
    // BT.709(sRGB)の原色と D65
    image.attributes.chromaticities = Some(exr::meta::attribute::Chromaticities { red: Vec2(0.64, 0.33), green: Vec2(0.3, 0.6), blue: Vec2(0.15, 0.06), white: Vec2(0.3127, 0.329) });
    image.write().to_file(path).map_err(|e| e.to_string())
}

fn write_png(path: &Path, w: u32, h: u32, depth: u8, rgba: &[u8]) -> Result<(), String> {
    let f = std::io::BufWriter::new(File::create(path).map_err(|e| e.to_string())?);
    let mut enc = png::Encoder::new(f, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(if depth == 16 { png::BitDepth::Sixteen } else { png::BitDepth::Eight });
    enc.set_compression(png::Compression::Fast);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(rgba).map_err(|e| e.to_string())?;
    wr.finish().map_err(|e| e.to_string())
}

/// 書き出しのミックスに、指定があればラウドネスの正規化をかける(書き出しのページが音声を取りに来たとき)
pub fn mix_for_job(core: &Arc<Core>, id: &str, mut pcm: Vec<f32>, sr: u32) -> Result<Vec<f32>, String> {
    let target = core.jobs.lock().unwrap().get(id).and_then(|j| j.loudness_target);
    let Some(t) = target else { return Ok(pcm) };
    let r = crate::audio::normalize_loudness(&mut pcm, sr, t.lufs, t.true_peak)?;
    core.log(
        "export",
        "info",
        format!("音量: {:.1} LUFS / {:.1} dBTP → {:.1} LUFS / {:.1} dBTP(ゲイン {:+.1} dB)", r.before.lufs, r.before.true_peak_db, r.after.lufs, r.after.true_peak_db, r.gain_db),
        json!({ "id": id }),
    );
    if let Some(j) = core.jobs.lock().unwrap().get_mut(id) {
        j.loudness = Some(r);
    }
    Ok(pcm)
}

/// フォルダの中の1つだけのファイルを out に移し、フォルダを消す
fn take_single(dir: &Path, out: &Path) -> Result<(), String> {
    let f = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().next().ok_or("画像が書かれなかった")?.path();
    std::fs::rename(f, out).map_err(|e| e.to_string())?;
    std::fs::remove_dir(dir).map_err(|e| e.to_string())
}

/// 書き出しを中止する(一時ファイルは消す。連番は書けたところまで残す)
pub fn cancel(core: &Arc<Core>, id: &str) {
    finish(core, id, false, "中止した");
}

pub fn progress(core: &Arc<Core>, id: &str, done: u64) {
    crate::queue::on_progress(core, id, done);
    let jobs = core.jobs.lock().unwrap();
    if let Some(j) = jobs.get(id).filter(|j| j.plan.route != Route::Memory) {
        let el = j.started.elapsed().as_secs_f64();
        let _ = core.app.emit_to("ui", "sb:export", json!({ "id": id, "state": "running", "done": done, "total": j.total, "elapsed": el }));
    }
}

/// 成功・失敗のどちらでも、ウィンドウと共有メモリを片付ける。成功時だけ名前を変える。
pub fn finish(core: &Arc<Core>, id: &str, ok: bool, message: &str) {
    let Some(mut j) = core.jobs.lock().unwrap().remove(id) else { return };
    while j.pending.load(Ordering::SeqCst) > 0 {
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(f) = j.file.take() {
        let _ = f.sync_all();
    }
    // 入力を閉じて ffmpeg が書き終えるのを待つ(失敗・中止なら止める)
    let encoder = j.encoder.lock().unwrap().take();
    let enc_result = match encoder {
        Some(e) if ok => e.finish(),
        Some(e) => {
            e.kill();
            Ok(())
        }
        None => Ok(()),
    };
    if let Some(f) = j.audio_tmp.take() {
        let _ = std::fs::remove_file(f);
    }
    let in_memory = j.plan.route == Route::Memory;
    let write_error = j.write_error.lock().unwrap().take();
    let mut timing = vec![];
    let result = if !ok {
        Err(message.to_string())
    } else if let Some(e) = write_error {
        Err(e)
    } else if let Err(e) = enc_result {
        Err(e)
    } else if in_memory {
        Ok(())
    } else {
        // 静止画は、フォルダに書いた1枚を取り出す
        let moved = if j.still { take_single(&j.part, &j.out) } else { std::fs::rename(&j.part, &j.out).map_err(|e| e.to_string()) };
        moved.and_then(|_| {
            // 連番はフォルダなので名前がそのまま、動画は拡張子を除いたもの
            let base = if j.out.is_dir() { j.out.file_name() } else { j.out.file_stem() }.unwrap_or_default().to_string_lossy().to_string();
            if let (Some(t), Some(dir)) = (&j.timing, j.out.parent()) {
                timing = t.write(dir, &base)?;
            }
            Ok(())
        })
    };
    if let Some(w) = core.app.get_webview(&j.label) {
        let key = j.id.clone();
        let _ = w.with_webview(move |_| wv2::release_shared_buffer(&key));
    }
    if let Some(w) = core.app.get_webview_window(&j.label) {
        let _ = w.close();
    }
    let el = j.started.elapsed().as_secs_f64();
    let exit_code = if result.is_ok() { 0 } else { 1 };
    let outcome = Outcome {
        ok: result.is_ok(),
        error: result.as_ref().err().cloned(),
        path: (!in_memory && result.is_ok()).then(|| j.out.clone()),
        images: std::mem::take(&mut j.images),
        elapsed: el,
        label: j.label.clone(),
        loudness: j.loudness,
        timing,
    };
    for w in j.waiters.drain(..) {
        let _ = w.send(outcome.clone());
    }
    if in_memory {
        if core.exit_after_export.load(Ordering::SeqCst) {
            core.app.exit(exit_code);
        }
        return;
    }
    match result {
        Ok(()) => {
            core.log("export", "info", format!("書き出し完了 {} ({:.1}秒)", j.out.display(), el), json!({ "id": id }));
            let _ = core.app.emit_to("ui", "sb:export", json!({ "id": id, "state": "done", "path": j.out, "elapsed": el, "total": j.total, "done": j.total }));
        }
        Err(e) => {
            // 失敗したら一時ファイルは残さない(連番は書けたところまで残す)
            if j.still {
                let _ = std::fs::remove_dir_all(&j.part);
            } else if !j.plan.sequence {
                let _ = std::fs::remove_file(&j.part);
            }
            core.log("export", "error", format!("書き出し失敗 {id}: {e}"), json!({ "id": id }));
            let _ = core.app.emit_to("ui", "sb:export", json!({ "id": id, "state": "failed", "error": e }));
        }
    }
    if core.exit_after_export.load(Ordering::SeqCst) {
        core.app.exit(exit_code);
    }
}
