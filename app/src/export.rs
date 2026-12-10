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
use crate::{workspace, wv2};

/// ファイルに書き出す形式(MCP の export とキューが受け付けるもの)
pub const FILE_FORMATS: [&str; 4] = ["mp4", "png", "exr", "prores"];

#[derive(Clone, Debug, Default, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOptions {
    pub work: String,
    /// "mp4" | "png" | "exr" | "prores"(ProRes 4444、アルファ付きの MOV。ffmpeg を使う)
    pub format: String,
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
    /// 色深度。連番PNGと ProRes は 8(既定)か 16、EXR は 16(既定、半精度)か 32(単精度)
    #[serde(default)]
    pub depth: Option<u8>,
    /// 連番PNGのアルファ: "straight"(既定)・"premultiplied"・"none"(黒の上に重ねて不透明にする)。
    /// EXR は決まりに合わせて "premultiplied"(既定)か "none"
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
    /// 音声を目標のラウドネスに合わせる(MP4のみ)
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
    pub format: String,
    pub part: PathBuf,
    pub out: PathBuf,
    pub file: Option<File>,
    pub width: u32,
    pub height: u32,
    /// 1チャンネルのビット数(8・16・32)
    pub depth: u8,
    /// EXR に書く見出し(fps と、値がリニアかどうか)
    pub fps: [u32; 2],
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
    /// prores: 起動した ffmpeg と、渡した音声の一時ファイル
    pub encoder: Option<crate::ffmpeg::Encoder>,
    pub audio_tmp: Option<PathBuf>,
    /// 終わったら結果を渡す相手(MCPのツールが待つ)
    pub waiters: Vec<tokio::sync::oneshot::Sender<Outcome>>,
}

/// 書き出しを始め、終わるまで待つ(MCPと sb render から使う)
pub async fn run(core: &Arc<Core>, opt: ExportOptions) -> Outcome {
    let id = match start(core, opt) {
        Ok(v) => v["id"].as_str().unwrap_or_default().to_string(),
        Err(e) => return Outcome { ok: false, error: Some(e), ..Default::default() },
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    match core.jobs.lock().unwrap().get_mut(&id) {
        Some(j) => j.waiters.push(tx),
        None => return Outcome { ok: false, error: Some("書き出しが始まらなかった".into()), ..Default::default() },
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
    let dir = workspace::work_dir(&core.ws, &opt.work).ok_or("作品がない")?;
    let p = workspace::read_project(&dir)?;
    let from = opt.from.unwrap_or(0);
    let to = opt.to.unwrap_or(p.duration).min(p.duration);
    if to <= from {
        return Err("書き出し範囲が空".into());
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
    let (width, height) = (opt.width.unwrap_or(p.width), opt.height.unwrap_or(p.height));
    if !(16..=16384).contains(&width) || !(16..=16384).contains(&height) {
        return Err("width・height は16〜16384".into());
    }
    if opt.format == "mp4" && (width % 2 != 0 || height % 2 != 0) {
        return Err("MP4の width・height は偶数にする".into());
    }
    let exr = opt.format == "exr";
    let depth = opt.depth.unwrap_or(if exr { 16 } else { 8 });
    if exr && depth != 16 && depth != 32 {
        return Err("EXR の depth は 16 か 32".into());
    }
    if !exr && depth != 8 && depth != 16 {
        return Err("depth は 8 か 16(32 は EXR だけ)".into());
    }
    let transfer = opt.transfer.clone().unwrap_or_else(|| "linear".into());
    if !["linear", "srgb"].contains(&transfer.as_str()) {
        return Err("transfer は linear か srgb".into());
    }
    if opt.transfer.is_some() && !exr {
        return Err("transfer を選べるのは EXR だけ".into());
    }
    if depth == 16 && !exr && opt.format != "png" && opt.format != "prores" {
        return Err("16bit は連番PNGと ProRes だけ".into());
    }
    let alpha = opt.alpha.clone().unwrap_or_else(|| if exr { "premultiplied" } else { "straight" }.into());
    if !["straight", "premultiplied", "none"].contains(&alpha.as_str()) {
        return Err("alpha は straight・premultiplied・none のどれか".into());
    }
    if exr && alpha == "straight" {
        return Err("EXR の alpha は premultiplied か none(ストレートは EXR の決まりに合わない)".into());
    }
    if alpha != "straight" && opt.format != "png" && !exr && !(opt.format == "prores" && alpha == "none") {
        return Err("alpha を選べるのは連番PNG(ProRes はストレートかなし。MP4はアルファを持たない)".into());
    }
    if let Some(m) = opt.motion_blur {
        if !(1..=64).contains(&m.samples) || !(m.shutter > 0.0 && m.shutter <= 1.0) {
            return Err("motionBlur は samples 1〜64、shutter 0より大きく1以下".into());
        }
    }
    if opt.loudness.is_some() && opt.format != "mp4" && opt.format != "prores" {
        return Err("loudness はMP4と ProRes だけ(音声を持つ形式)".into());
    }
    // 同じ秒に同じ作品を書き出すと名前がぶつかるので、あれば番号を付ける(上書きしない)
    let taken = |b: &str| ["", ".mp4", ".part", ".mp4.part", ".mov", ".mov.part", "_ae.jsx", "_blender.py"].iter().any(|ext| renders.join(format!("{b}{ext}")).exists());
    if taken(&base) {
        let mut n = 2;
        while taken(&format!("{base}-{n}")) {
            n += 1;
        }
        base = format!("{base}-{n}");
    }
    let (out, part, file) = match opt.format.as_str() {
        "mp4" => {
            let out = renders.join(format!("{base}.mp4"));
            let part = renders.join(format!("{base}.mp4.part"));
            let f = File::create(&part).map_err(|e| e.to_string())?;
            (out, part, Some(f))
        }
        "prores" => (renders.join(format!("{base}.mov")), renders.join(format!("{base}.mov.part")), None),
        "png" | "exr" => {
            let out = renders.join(&base);
            let part = renders.join(format!("{base}.part"));
            std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
            (out, part, None)
        }
        // 画像はメモリで返すのでファイルは作らない
        "frames" | "sheet" => (PathBuf::new(), PathBuf::new(), None),
        f => return Err(format!("未対応の形式 {f}")),
    };
    let timing = if opt.timing && FILE_FORMATS.contains(&opt.format.as_str()) {
        let sequence = opt.format == "png" || exr;
        let name = out.file_name().unwrap_or_default().to_string_lossy().to_string();
        let footage = crate::timing::Footage {
            path: if sequence { format!("{name}/frame_{from:06}.{}", opt.format) } else { name },
            sequence,
            alpha: if opt.format == "mp4" { "none".into() } else { alpha.clone() },
        };
        Some(crate::timing::scripts(&dir, &opt.work, &p, from, to, (width, height), Some(footage))?)
    } else {
        None
    };
    let mut extra_q = if exr { format!("&transfer={transfer}") } else { String::new() };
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
    if opt.format == "frames" || opt.format == "sheet" {
        extra_q.push_str(&format!("&maxSize={}", opt.max_size.unwrap_or(1024).clamp(64, 4096)));
        if opt.image_format.as_deref() == Some("png") {
            extra_q.push_str("&img=png");
        }
    }
    let id = format!("job{}", core.next_id());
    let label = format!("export-{id}");
    core.last_render.lock().unwrap().insert(opt.work.clone(), label.clone());
    let order = opt.order.clone().unwrap_or_else(|| "forward".into());
    if (opt.format == "mp4" || opt.format == "prores") && order != "forward" {
        return Err("MP4と ProRes は順方向でしか書き出せない".into());
    }
    // ProRes: 音声をミックスして一時ファイルにし(MP4はページが取りに来るが、ProRes は ffmpeg に直接渡す)、ffmpeg を起動する
    let mut loudness = None;
    let (encoder, audio_tmp) = if opt.format == "prores" {
        let audio_tmp = if !crate::audio::has_audio(&dir, &p) {
            None
        } else {
            let mut pcm = crate::audio::mixdown(&dir, &p, 48000, from, to)?;
            if let Some(t) = opt.loudness {
                let r = crate::audio::normalize_loudness(&mut pcm, 48000, t.lufs, t.true_peak)?;
                core.log("export", "info", format!("音量: {:.1} LUFS / {:.1} dBTP → {:.1} LUFS / {:.1} dBTP(ゲイン {:+.1} dB)", r.before.lufs, r.before.true_peak_db, r.after.lufs, r.after.true_peak_db, r.gain_db), json!({ "id": id }));
                loudness = Some(r);
            }
            let f = renders.join(format!("{base}.audio.part"));
            std::fs::write(&f, pcm.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).map_err(|e| e.to_string())?;
            Some(f)
        };
        let spec = crate::ffmpeg::ProresSpec { out: &part, width, height, fps: p.fps, depth, audio: audio_tmp.as_deref() };
        match crate::ffmpeg::Encoder::prores(&spec) {
            Ok(e) => (Some(e), audio_tmp),
            Err(e) => {
                if let Some(f) = &audio_tmp {
                    let _ = std::fs::remove_file(f);
                }
                return Err(e);
            }
        }
    } else {
        (None, None)
    };
    let mut extra = format!("&job={id}&format={}&from={from}&to={to}&order={order}&w={width}&h={height}&depth={depth}&alpha={alpha}{extra_q}", opt.format);
    if let Some(m) = opt.motion_blur.filter(|m| m.samples > 1) {
        extra.push_str(&format!("&mbs={}&mbsh={}", m.samples, m.shutter));
    }
    let url = core.host_url(&label, &opt.work, "export", &extra);
    core.jobs.lock().unwrap().insert(
        id.clone(),
        Job {
            id: id.clone(),
            label: label.clone(),
            format: opt.format.clone(),
            part,
            out,
            file,
            width,
            height,
            depth,
            fps: p.fps,
            linear: transfer == "linear",
            timing,
            total: to - from,
            loudness_target: opt.loudness,
            loudness,
            shared: None,
            pending: Arc::new(AtomicUsize::new(0)),
            write_error: Arc::new(Mutex::new(None)),
            started: Instant::now(),
            images: vec![],
            waiters: vec![],
            encoder,
            audio_tmp,
        },
    );
    // visible(false) のウィンドウはページからは表示中に見え、間引かれない(フェーズ0)。
    // プレビューと環境を共有すると遅くなる回があったので、データフォルダを分ける。
    WebviewWindowBuilder::new(&core.app, &label, WebviewUrl::External(url))
        .title(format!("export {id}"))
        .data_directory(core.data.join("webview").join("export"))
        .additional_browser_args(SKETCH_ARGS)
        .inner_size(640.0, 360.0)
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    core.log("export", "info", format!("書き出し開始 {id} ({}、{} フレーム)", opt.format, to - from), json!({ "id": id }));
    Ok(json!({ "id": id }))
}

/// 連番PNG用の共有メモリを作ってページへ渡す(ページが準備できたと知らせてから呼ぶ)。
pub fn post_buffer(core: &Arc<Core>, id: &str) -> Result<(), String> {
    let (label, size, w, h) = {
        let jobs = core.jobs.lock().unwrap();
        let j = jobs.get(id).ok_or("no job")?;
        (j.label.clone(), j.width as usize * j.height as usize * j.depth as usize / 2, j.width, j.height)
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
    // ProRes: 順番どおりに届くので、そのまま ffmpeg へ流す(16bit はページがリトルエンディアンで書き、ffmpeg も rgba64le で受ける)
    {
        let mut jobs = core.jobs.lock().unwrap();
        let j = jobs.get_mut(id).ok_or("no job")?;
        if j.format == "prores" {
            let (ptr, size) = j.shared.ok_or("no shared buffer")?;
            let frame = unsafe { std::slice::from_raw_parts(ptr as *const u8, size) };
            return j.encoder.as_mut().ok_or("ffmpeg が動いていない")?.write(frame);
        }
    }
    let (ptr, size, spec, path, pending, error) = {
        let jobs = core.jobs.lock().unwrap();
        let j = jobs.get(id).ok_or("no job")?;
        let (ptr, size) = j.shared.ok_or("no shared buffer")?;
        let spec = FrameSpec { width: j.width, height: j.height, depth: j.depth, fps: j.fps, linear: j.linear };
        (ptr, size, spec, j.part.join(format!("frame_{index:06}.{}", j.format)), j.pending.clone(), j.write_error.clone())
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

/// 書き出しを中止する(一時ファイルは消す。連番は書けたところまで残す)
pub fn cancel(core: &Arc<Core>, id: &str) {
    finish(core, id, false, "中止した");
}

pub fn progress(core: &Arc<Core>, id: &str, done: u64) {
    crate::queue::on_progress(core, id, done);
    let jobs = core.jobs.lock().unwrap();
    if let Some(j) = jobs.get(id).filter(|j| j.format != "frames" && j.format != "sheet") {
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
    // ProRes: 入力を閉じて ffmpeg が書き終えるのを待つ(失敗・中止なら止める)
    let enc_result = match j.encoder.take() {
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
    let in_memory = j.format == "frames" || j.format == "sheet";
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
        std::fs::rename(&j.part, &j.out).map_err(|e| e.to_string()).and_then(|_| {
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
            if j.format == "mp4" || j.format == "prores" {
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
