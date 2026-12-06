//! 動画素材。ffprobe で中身を調べ、WebCodecs でそのまま読めるもの(H.264・VP9・VP8・AV1、固定フレームレート)は元のファイルを、
//! それ以外(ProRes・DNxHR などの中間コーデック、可変フレームレート)は ffmpeg で固定フレームレートの VP9 のプロキシを .cache/proxies/ に作って使う。
//! アルファのある素材は、プロキシでもアルファを残す(VP9 のアルファ。Mediabunny が読む)。元の素材は変えない。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

/// WebCodecs でそのまま読めるコーデック(ffprobe の codec_name)
const DIRECT: [&str; 4] = ["h264", "vp9", "vp8", "av1"];

fn run(cmd: &mut Command) -> Result<std::process::Output, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.output().map_err(|e| e.to_string())
}

fn rate(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once('/')?;
    let (a, b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
    (a > 0 && b > 0).then_some((a, b))
}

/// ffprobe で映像トラックを調べる
pub fn probe(file: &Path) -> Result<Value, String> {
    let bin = crate::ffmpeg::probe_path().ok_or("ffprobe が見つからない(tools/fetch-ffmpeg.sh)")?;
    let out = run(Command::new(bin).args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,pix_fmt,width,height,r_frame_rate,avg_frame_rate,nb_frames:format=duration,format_name", "-of", "json"]).arg(file))?;
    if !out.status.success() {
        return Err(format!("動画を読めない: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let s = v["streams"].get(0).cloned().ok_or("映像のトラックがない")?;
    let r = rate(s["r_frame_rate"].as_str().unwrap_or("")).ok_or("フレームレートが分からない")?;
    let avg = rate(s["avg_frame_rate"].as_str().unwrap_or(""));
    let pix = s["pix_fmt"].as_str().unwrap_or("");
    // 可変フレームレート: 平均と名目のフレームレートが(誤差を超えて)違う
    let vfr = avg.is_some_and(|a| ((a.0 as f64 / a.1 as f64) - (r.0 as f64 / r.1 as f64)).abs() > 0.01);
    Ok(json!({
        "codec": s["codec_name"],
        "pixFmt": pix,
        "alpha": pix.starts_with("yuva") || pix.contains("rgba") || pix.contains("argb") || pix.contains("bgra") || pix.starts_with("gbrap") || pix.starts_with("ya"),
        "width": s["width"],
        "height": s["height"],
        "fps": [r.0, r.1],
        "vfr": vfr,
        "duration": v["format"]["duration"].as_str().and_then(|d| d.parse::<f64>().ok()),
        "container": v["format"]["format_name"],
    }))
}

/// 素材を WebCodecs で読める形にする。戻り値は { file: 読むファイル(作品からの相対パス), proxy, ...probe }
pub fn prepare(work_dir: &Path, rel: &str) -> Result<Value, String> {
    let src = crate::workspace::safe_rel(work_dir, rel).filter(|f| f.is_file()).ok_or(format!("{rel} がない"))?;
    let info = probe(&src)?;
    let codec = info["codec"].as_str().unwrap_or("");
    let alpha = info["alpha"].as_bool().unwrap_or(false);
    // VP8・VP9 以外のアルファ(H.264 にはない)や可変フレームレートはプロキシにする
    let direct = DIRECT.contains(&codec) && !info["vfr"].as_bool().unwrap_or(false) && (!alpha || codec == "vp9" || codec == "vp8");
    let mut out = info.clone();
    if direct {
        out["file"] = json!(rel);
        out["proxy"] = json!(false);
        return Ok(out);
    }
    let proxy = proxy_path(work_dir, &src)?;
    if !proxy.is_file() {
        make_proxy(&src, &proxy, &info)?;
    }
    out["file"] = json!(proxy.strip_prefix(work_dir).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/"));
    out["proxy"] = json!(true);
    Ok(out)
}

/// プロキシの場所: 元のファイルの場所・大きさ・更新時刻から名前を決める(元が変われば作り直す)
fn proxy_path(work_dir: &Path, src: &Path) -> Result<PathBuf, String> {
    let m = std::fs::metadata(src).map_err(|e| e.to_string())?;
    let mut h = blake3::Hasher::new();
    h.update(src.to_string_lossy().as_bytes());
    h.update(&m.len().to_le_bytes());
    if let Ok(t) = m.modified().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).map_err(std::io::Error::other)) {
        h.update(&t.as_nanos().to_le_bytes());
    }
    let dir = work_dir.join(".cache").join("proxies");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(format!("{}.webm", &h.finalize().to_hex()[..16])))
}

/// VP9(libvpx、BSD)の固定フレームレートのプロキシ。アルファがあれば yuva420p で残す。音声は入れない(音声トラックは別に扱う)
fn make_proxy(src: &Path, dst: &Path, info: &Value) -> Result<(), String> {
    let bin = crate::ffmpeg::path().ok_or("ffmpeg が見つからない(tools/fetch-ffmpeg.sh)")?;
    let fps = format!("{}/{}", info["fps"][0], info["fps"][1]);
    let pix = if info["alpha"].as_bool().unwrap_or(false) { "yuva420p" } else { "yuv420p" };
    let part = dst.with_extension("webm.part");
    let out = run(Command::new(bin)
        .args(["-v", "error", "-y", "-i"])
        .arg(src)
        .args(["-an", "-fps_mode", "cfr", "-r", &fps, "-c:v", "libvpx-vp9", "-pix_fmt", pix, "-b:v", "0", "-crf", "24", "-deadline", "good", "-cpu-used", "4", "-row-mt", "1", "-f", "webm"])
        .arg(&part))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("プロキシを作れない: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    std::fs::rename(&part, dst).map_err(|e| e.to_string())
}
