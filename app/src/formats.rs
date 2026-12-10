//! 書き出しの形式と設定。形式ごとに使える設定を確かめて、描き方(ページに渡す値)と ffmpeg の引数を決める。
//! 描くのと書くのは export.rs、ffmpeg の起動は ffmpeg.rs。

use std::path::Path;

use crate::export::ExportOptions;
use crate::ffmpeg;
use crate::workspace::Project;

/// ファイルに書き出す形式(MCP の export とキューが受け付けるもの)
pub const FILE_FORMATS: [&str; 14] = ["mp4", "webm", "prores", "dnxhr", "gif", "webp", "apng", "png", "jpeg", "tiff", "exr", "wav", "flac", "mp3"];

const QUALITIES: [&str; 4] = ["low", "medium", "high", "max"];

/// フレームの行き先
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route {
    /// ページの中の WebCodecs + Mediabunny(H.264 の MP4)
    Page,
    /// 共有メモリで受け取り、Rust で1枚ずつ書く(PNG・EXR)
    Native,
    /// 共有メモリで受け取り、ffmpeg に流す
    Pipe,
    /// 描かずに音声だけを書く
    Audio,
    /// 画像をメモリで返す(frames・sheet)
    Memory,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub format: String,
    pub route: Route,
    /// ファイル(連番なら1枚ごと)の拡張子
    pub ext: &'static str,
    /// 1フレーム1ファイルの形式
    pub sequence: bool,
    pub codec: String,
    /// 指定された色深度と、ページから受け取る深度(8・16・32)
    pub depth: u8,
    pub page_depth: u8,
    /// "straight"・"premultiplied"・"none"
    pub alpha: String,
    /// 出力のフレームレートと、フレーム数
    pub fps: [u32; 2],
    pub total: u64,
    /// 描く大きさと、縮めたあとの大きさ
    pub size: (u32, u32),
    pub out_size: (u32, u32),
    pub quality: String,
    /// 指定されたビットレート(bps)
    bitrate: Option<f64>,
    repeat: bool,
    dither: String,
    /// 音声を入れる形式で、外す指定もない
    pub sound: bool,
}

/// 小数の fps を有理数にする(29.97 などは 30000/1001)
fn rational(f: f64) -> [u32; 2] {
    for n in [24u32, 30, 48, 60, 120] {
        if (f - n as f64 * 1000.0 / 1001.0).abs() < 0.01 {
            return [n * 1000, 1001];
        }
    }
    if (f - f.round()).abs() < 1e-6 {
        [f.round() as u32, 1]
    } else {
        [(f * 1000.0).round() as u32, 1000]
    }
}

pub fn plan(opt: &ExportOptions, p: &Project, from: u64, to: u64) -> Result<Plan, String> {
    let f = opt.format.as_str();
    let memory = f == "frames" || f == "sheet";
    if !memory && !FILE_FORMATS.contains(&f) {
        return Err(format!("未対応の形式 {f}(使えるのは {})", FILE_FORMATS.join("・")));
    }
    let is = |list: &[&str]| list.contains(&f);
    let one_of = |name: &str, v: &str, list: &[&str]| if list.contains(&v) { Ok(()) } else { Err(format!("{f} の {name} は {}(指定は {v})", list.join("・"))) };
    let reject = |given: bool, name: &str, ok: bool, where_: &str| if given && !ok { Err(format!("{name} を選べるのは {where_}")) } else { Ok(()) };

    // 大きさ
    let size = (opt.width.unwrap_or(p.width), opt.height.unwrap_or(p.height));
    if !(16..=16384).contains(&size.0) || !(16..=16384).contains(&size.1) {
        return Err("width・height は16〜16384".into());
    }
    let scale = opt.scale.unwrap_or(1.0);
    if !(0.05..=1.0).contains(&scale) {
        return Err("scale は 0.05〜1(作品より大きく書き出すには width・height を指定する)".into());
    }
    let scaled = scale < 1.0;
    reject(scaled, "scale", !is(&["png", "exr"]) && !memory, "動画・GIF・WebP・APNG・JPEG・TIFF(PNG と EXR は width・height で指定する)")?;

    // コーデック
    let codecs: &[&str] = match f {
        "mp4" => &["h264", "h265", "av1"],
        "webm" => &["vp9", "av1"],
        "prores" => &["4444", "4444xq", "422hq", "422", "422lt", "422proxy"],
        "dnxhr" => &["hqx", "444", "hq", "sq", "lb"],
        _ => &[],
    };
    let codec = match (&opt.codec, codecs.first()) {
        (Some(c), Some(_)) => {
            one_of("codec", c, codecs)?;
            c.clone()
        }
        (Some(_), None) => return Err("codec を選べるのは mp4・webm・prores・dnxhr".into()),
        (None, d) => d.copied().unwrap_or_default().to_string(),
    };

    // 画質
    let quality = opt.quality.clone().unwrap_or_else(|| "high".into());
    one_of("quality", &quality, &QUALITIES)?;
    reject(opt.quality.is_some(), "quality", is(&["mp4", "webm", "gif", "webp", "jpeg", "mp3"]), "mp4・webm・gif・webp・jpeg・mp3")?;
    reject(opt.bitrate.is_some(), "bitrate", is(&["mp4", "webm"]), "mp4・webm")?;
    if opt.bitrate.is_some_and(|b| !(0.1..=1000.0).contains(&b)) {
        return Err("bitrate は 0.1〜1000(Mbps)".into());
    }

    // 色深度
    let (default_depth, depths): (u8, &[u8]) = match f {
        "mp4" if codec != "h264" => (8, &[8, 10]),
        "webm" if codec == "av1" => (8, &[8, 10]),
        "png" | "tiff" => (8, &[8, 16]),
        "prores" | "dnxhr" => (16, &[8, 16]),
        "exr" => (16, &[16, 32]),
        "wav" => (24, &[16, 24, 32]),
        "flac" => (24, &[16, 24]),
        _ => (8, &[8]),
    };
    let depth = opt.depth.unwrap_or(default_depth);
    if !depths.contains(&depth) {
        return Err(format!("{f}{} の depth は {}(指定は {depth})", if codec.is_empty() { String::new() } else { format!("({codec})") }, depths.iter().map(u8::to_string).collect::<Vec<_>>().join("・")));
    }

    // アルファ
    let alphas: &[&str] = match f {
        "png" => &["straight", "premultiplied", "none"],
        "exr" => &["premultiplied", "none"],
        "webm" if codec == "vp9" => &["straight", "none"],
        "prores" if codec.starts_with("4444") => &["straight", "none"],
        "gif" | "webp" | "apng" | "tiff" => &["straight", "none"],
        _ => &["none"],
    };
    let alpha = opt.alpha.clone().unwrap_or_else(|| alphas[0].into());
    one_of("alpha", &alpha, alphas)?;
    if let Some(t) = &opt.transfer {
        reject(true, "transfer", f == "exr", "exr")?;
        one_of("transfer", t, &["linear", "srgb"])?;
    }

    // 繰り返しと、GIF の色の減らし方
    reject(opt.repeat.is_some(), "repeat", is(&["gif", "webp", "apng"]), "gif・webp・apng")?;
    let dither = opt.dither.clone().unwrap_or_else(|| "diffusion".into());
    reject(opt.dither.is_some(), "dither", f == "gif", "gif")?;
    one_of("dither", &dither, &["diffusion", "ordered", "none"])?;

    // フレームレート(下げるだけ)。GIF の時刻は1/100秒単位で、50fps を超えるとまともに再生されない
    let own = p.fps_f64();
    let mut fps = p.fps;
    if let Some(v) = opt.fps {
        if !(v >= 1.0 && v <= own + 0.01) {
            return Err(format!("fps は1以上、作品の {own:.3} 以下"));
        }
        if (v - own).abs() > 0.01 {
            fps = rational(v);
        }
    } else if f == "gif" && own > 50.0 {
        fps = [p.fps[0], p.fps[1] * 2];
    }
    reject(opt.fps.is_some(), "fps", !is(&["wav", "flac", "mp3"]) && !memory, "動画と連番")?;
    let ratio = (fps[0] as f64 * p.fps[1] as f64) / (fps[1] as f64 * p.fps[0] as f64);
    let still = opt.still;
    let sequence = is(&["png", "jpeg", "tiff", "exr"]);
    reject(still, "still", sequence, "png・jpeg・tiff・exr")?;
    let total = if still { 1 } else { (((to - from) as f64 * ratio) - 1e-9).ceil().max(1.0) as u64 };

    // 音声
    let video_sound = is(&["mp4", "webm", "prores", "dnxhr"]);
    reject(opt.audio.is_some(), "audio", video_sound, "音声を持つ動画(mp4・webm・prores・dnxhr)")?;
    let audio_only = is(&["wav", "flac", "mp3"]);
    let sound = audio_only || (video_sound && opt.audio != Some(false));
    reject(opt.loudness.is_some(), "loudness", sound, "音声を持つ形式(audio: false とは一緒に使えない)")?;
    if let Some(m) = opt.motion_blur {
        if !(1..=64).contains(&m.samples) || !(m.shutter > 0.0 && m.shutter <= 1.0) {
            return Err("motionBlur は samples 1〜64、shutter 0より大きく1以下".into());
        }
    }

    let route = match f {
        "frames" | "sheet" => Route::Memory,
        "png" | "exr" => Route::Native,
        "wav" | "flac" | "mp3" => Route::Audio,
        // 縮めるときは ffmpeg に任せる
        "mp4" if codec == "h264" && !scaled => Route::Page,
        _ => Route::Pipe,
    };
    let order = opt.order.as_deref().unwrap_or("forward");
    if order != "forward" && route != Route::Native {
        return Err("order を選べるのは png・exr(ほかは順方向でしか書けない)".into());
    }

    // 縮めた大きさ。YUV 4:2:0・4:2:2 の形式は偶数でないと書けない
    let even = is(&["mp4", "webm", "dnxhr", "prores"]);
    let shrink = |v: u32| {
        let s = v as f64 * scale;
        if even { ((s / 2.0).round() as u32 * 2).max(2) } else { (s.round() as u32).max(1) }
    };
    let out_size = if scaled { (shrink(size.0), shrink(size.1)) } else { size };
    if even && (out_size.0 % 2 != 0 || out_size.1 % 2 != 0) {
        return Err(format!("{f} の width・height は偶数にする"));
    }
    if f == "dnxhr" && (out_size.0 < 256 || out_size.1 < 120) {
        return Err("dnxhr は 256×120 以上".into());
    }

    Ok(Plan {
        format: f.into(),
        route,
        ext: match f {
            "prores" | "dnxhr" => "mov",
            "jpeg" => "jpg",
            "tiff" => "tif",
            "apng" => "png",
            _ => FILE_FORMATS.iter().find(|x| **x == f).copied().unwrap_or(""),
        },
        sequence,
        page_depth: match (f, depth) {
            ("exr", d) => d,
            (_, d) if d > 8 => 16,
            _ => 8,
        },
        codec,
        depth,
        alpha,
        fps,
        total,
        size,
        out_size,
        quality,
        bitrate: opt.bitrate.map(|m| m * 1e6),
        repeat: opt.repeat.unwrap_or(true),
        dither,
        sound,
    })
}

impl Plan {
    fn scaled(&self) -> bool {
        self.size != self.out_size
    }

    /// ページから受け取るアルファ。縮めるときはプリマルチプライドで受け取る(ストレートのまま縮めると、透明な部分の黒が縁ににじむ)
    pub fn page_alpha(&self) -> &str {
        if self.scaled() && self.alpha != "none" { "premultiplied" } else { &self.alpha }
    }

    /// 映像のビットレート(bps)。指定がなければ画質から決める
    pub fn video_bitrate(&self) -> f64 {
        let per_pixel = match self.quality.as_str() {
            "low" => 0.05,
            "medium" => 0.1,
            "max" => 0.4,
            _ => 0.2,
        };
        let codec = match self.codec.as_str() {
            "h265" => 0.6,
            "av1" | "vp9" => 0.5,
            _ => 1.0,
        };
        self.bitrate.unwrap_or_else(|| (per_pixel * codec * self.out_size.0 as f64 * self.out_size.1 as f64 * self.fps[0] as f64 / self.fps[1] as f64).max(200_000.0))
    }

    fn by_quality<'a>(&self, v: [&'a str; 4]) -> &'a str {
        v[QUALITIES.iter().position(|q| *q == self.quality).unwrap_or(2)]
    }

    /// 音声のコーデックの引数
    fn audio_args(&self) -> Vec<String> {
        let a: &[&str] = match self.format.as_str() {
            "mp4" => &["-c:a", "aac", "-b:a", if self.quality == "max" { "320k" } else { "192k" }],
            "webm" => &["-c:a", "libopus", "-b:a", "160k"],
            "prores" | "dnxhr" => &["-c:a", "pcm_s24le"],
            "wav" => match self.depth {
                16 => &["-c:a", "pcm_s16le"],
                32 => &["-c:a", "pcm_f32le"],
                _ => &["-c:a", "pcm_s24le"],
            },
            "flac" => {
                if self.depth == 16 {
                    &["-c:a", "flac", "-sample_fmt", "s16"]
                } else {
                    &["-c:a", "flac", "-sample_fmt", "s32", "-bits_per_raw_sample", "24"]
                }
            }
            "mp3" => &["-c:a", "libmp3lame", "-b:a", self.by_quality(["128k", "192k", "256k", "320k"])],
            _ => &[],
        };
        a.iter().map(|s| s.to_string()).collect()
    }

    /// 映像のフィルターとコーデックの引数
    fn video_args(&self) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = vec![];
        let mut chain: Vec<String> = vec![];
        let keep_alpha = self.alpha != "none";
        const FLAGS: &str = "flags=lanczos+accurate_rnd+full_chroma_int";
        if self.scaled() {
            let (w, h) = self.out_size;
            if keep_alpha {
                chain.push(format!("format={}", if self.page_depth == 16 { "gbrap16le" } else { "gbrap" }));
                chain.push(format!("scale={w}:{h}:{FLAGS}"));
                chain.push("unpremultiply=inplace=1".into());
            } else {
                chain.push(format!("scale={w}:{h}:{FLAGS}"));
            }
        }
        // RGB から BT.709・リミテッドレンジの YUV へ。色情報はフレームの値が優先されるので、setparams でフレームにも付ける
        // (ffmpeg 9.1 で -color_primaries だけでは unknown になった)
        let yuv = |fmt: &str| format!("scale=out_color_matrix=bt709:out_range=limited:{FLAGS},format={fmt},setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709");
        let tags = ["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv"];
        let mut codec: Vec<String> = vec![];
        let mut add = |a: &[&str]| codec.extend(a.iter().map(|s| s.to_string()));
        match self.format.as_str() {
            "mp4" | "webm" if self.codec != "vp9" => {
                let (name, fmt) = ffmpeg::pick_encoder(&self.codec, self.depth == 10, self.out_size)?;
                chain.push(yuv(fmt));
                let b = self.video_bitrate();
                add(&["-c:v", name, "-b:v", &format!("{b:.0}")]);
                if name != "libsvtav1" && name != "libkvazaar" {
                    add(&["-maxrate", &format!("{:.0}", b * 1.5), "-bufsize", &format!("{:.0}", b * 2.0)]);
                }
                if name.ends_with("_nvenc") {
                    add(&["-preset", "p5", "-tune", "hq", "-rc", "vbr"]);
                }
                if name == "libsvtav1" {
                    add(&["-preset", "8"]);
                }
                add(&["-g", &((self.fps[0] as f64 / self.fps[1] as f64 * 2.0).round().max(1.0) as u32).to_string()]);
                if self.format == "mp4" {
                    if self.codec == "h265" {
                        // QuickTime は hvc1 のタグでないと開かない
                        add(&["-tag:v", "hvc1"]);
                    }
                    add(&["-movflags", "+faststart"]);
                }
                add(&tags);
            }
            "webm" => {
                chain.push(yuv(if keep_alpha { "yuva420p" } else { "yuv420p" }));
                add(&["-c:v", "libvpx-vp9", "-deadline", "good", "-cpu-used", "4", "-row-mt", "1", "-tile-columns", "2"]);
                if self.bitrate.is_some() {
                    add(&["-b:v", &format!("{:.0}", self.video_bitrate())]);
                } else {
                    add(&["-b:v", "0", "-crf", self.by_quality(["40", "33", "24", "15"])]);
                }
                if keep_alpha {
                    add(&["-auto-alt-ref", "0"]);
                }
                add(&tags);
            }
            "prores" => {
                let full = self.codec.starts_with("4444");
                chain.push(yuv(if full && keep_alpha { "yuva444p10le" } else if full { "yuv444p10le" } else { "yuv422p10le" }));
                let profile = match self.codec.as_str() {
                    "422hq" => "hq",
                    "422" => "standard",
                    "422lt" => "lt",
                    "422proxy" => "proxy",
                    c => c,
                };
                add(&["-c:v", "prores_ks", "-profile:v", profile, "-vendor", "apl0"]);
                if full && keep_alpha {
                    add(&["-alpha_bits", "16"]);
                }
                add(&tags);
            }
            "dnxhr" => {
                chain.push(yuv(match self.codec.as_str() {
                    "444" => "yuv444p10le",
                    "hqx" => "yuv422p10le",
                    _ => "yuv422p",
                }));
                add(&["-c:v", "dnxhd", "-profile:v", &format!("dnxhr_{}", self.codec)]);
                add(&tags);
            }
            "gif" => {
                // 全体を見て1つのパレットを決める。そのためにフレームを溜めるので、大きいときはフレームごとのパレットにする
                let bytes = self.out_size.0 as u64 * self.out_size.1 as u64 * 4 * self.total;
                let (stats, new) = if bytes > 1_500_000_000 { ("single", ":new=1") } else { ("full", "") };
                let dither = match self.dither.as_str() {
                    "ordered" => "bayer:bayer_scale=3",
                    "none" => "none",
                    _ => "sierra2_4a",
                };
                let colors = self.by_quality(["64", "128", "256", "256"]);
                chain.push(format!(
                    "split[a][b];[a]palettegen=max_colors={colors}:reserve_transparent={}:stats_mode={stats}[p];[b][p]paletteuse=dither={dither}:alpha_threshold=128{new}",
                    keep_alpha as u8
                ));
                add(&["-c:v", "gif", "-loop", if self.repeat { "0" } else { "-1" }]);
            }
            "webp" => {
                chain.push("format=bgra".into());
                add(&["-c:v", "libwebp_anim", "-compression_level", "4", "-loop", if self.repeat { "0" } else { "1" }]);
                if self.quality == "max" {
                    add(&["-lossless", "1"]);
                } else {
                    add(&["-quality", self.by_quality(["50", "75", "90", "100"])]);
                }
            }
            "apng" => {
                chain.push(if keep_alpha { "format=rgba" } else { "format=rgb24" }.into());
                add(&["-c:v", "apng", "-pred", "mixed", "-plays", if self.repeat { "0" } else { "1" }]);
            }
            "tiff" => {
                chain.push(format!("format={}", match (self.depth, keep_alpha) { (16, true) => "rgba64le", (16, false) => "rgb48le", (_, true) => "rgba", _ => "rgb24" }));
                add(&["-c:v", "tiff", "-compression_algo", "deflate"]);
            }
            "jpeg" => {
                // JPEG は BT.601・フルレンジの決まり。画質が高いときは色を間引かない
                let fmt = if matches!(self.quality.as_str(), "high" | "max") { "yuv444p" } else { "yuv420p" };
                chain.push(format!("scale=out_color_matrix=bt601:out_range=full:{FLAGS},format={fmt}"));
                let q = self.by_quality(["10", "5", "2", "1"]);
                add(&["-c:v", "mjpeg", "-color_range", "pc", "-qmin", "1", "-q:v", q]);
            }
            f => return Err(format!("{f} は ffmpeg で書けない")),
        }
        out.push("-vf".into());
        out.push(chain.join(","));
        out.extend(codec);
        Ok(out)
    }

    /// ffmpeg を起動する。out は書き込み先のファイル(連番ならフォルダ)、first は連番の最初の番号
    pub fn encoder(&self, out: &Path, audio: Option<&Path>, first: u64) -> Result<ffmpeg::Encoder, String> {
        let muxer = match self.format.as_str() {
            "prores" | "dnxhr" => "mov",
            "jpeg" | "tiff" => "image2",
            f => f,
        };
        let mut args: Vec<String> = vec![];
        let video = (self.route == Route::Pipe).then_some(ffmpeg::Input { size: self.size, fps: self.fps, depth: self.page_depth });
        if video.is_some() {
            args.extend(self.video_args()?);
        }
        if audio.is_some() {
            args.extend(self.audio_args());
        }
        let target = if self.sequence {
            args.extend(["-start_number".into(), first.to_string()]);
            out.join(format!("frame_%06d.{}", self.ext))
        } else {
            out.to_path_buf()
        };
        args.extend(["-f".into(), muxer.into()]);
        ffmpeg::Encoder::start(video, audio, &args, &target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        serde_json::from_str(r#"{"version":1,"width":1920,"height":1080,"fps":[30,1],"duration":90}"#).unwrap()
    }
    fn make(json: &str) -> Result<Plan, String> {
        plan(&serde_json::from_str(json).unwrap(), &project(), 0, 90)
    }

    #[test]
    fn defaults() {
        let p = make(r#"{"work":"w","format":"mp4"}"#).unwrap();
        assert_eq!((p.route, p.total, p.video_bitrate() as u64), (Route::Page, 90, 12_441_600));
        let p = make(r#"{"work":"w","format":"prores"}"#).unwrap();
        assert_eq!((p.route, p.alpha.as_str(), p.page_depth), (Route::Pipe, "straight", 16));
        assert_eq!(make(r#"{"work":"w","format":"prores","codec":"422"}"#).unwrap().alpha, "none");
    }

    #[test]
    fn fps_and_scale() {
        let p = make(r#"{"work":"w","format":"gif","fps":12,"scale":0.25}"#).unwrap();
        assert_eq!((p.total, p.out_size, p.page_alpha()), (36, (480, 270), "premultiplied"));
        assert_eq!(make(r#"{"work":"w","format":"mp4","scale":0.33}"#).unwrap().out_size, (634, 356));
        assert_eq!(rational(23.976), [24000, 1001]);
        assert_eq!(rational(12.5), [12500, 1000]);
    }

    #[test]
    fn refuses_settings_that_do_not_apply() {
        for bad in [
            r#"{"work":"w","format":"mp4","alpha":"straight"}"#,
            r#"{"work":"w","format":"mp4","depth":10}"#,
            r#"{"work":"w","format":"png","quality":"low"}"#,
            r#"{"work":"w","format":"png","scale":0.5}"#,
            r#"{"work":"w","format":"gif","fps":60}"#,
            r#"{"work":"w","format":"mp4","still":true}"#,
            r#"{"work":"w","format":"webm","order":"reverse"}"#,
            r#"{"work":"w","format":"avi"}"#,
        ] {
            assert!(make(bad).is_err(), "{bad}");
        }
    }
}
