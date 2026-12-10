//! ffmpeg(LGPLビルド)の場所と、書き出しのための起動。起動とパイプは ffmpeg-sidecar(MIT)を使う。
//! フレームは書き出し用のWebViewから共有メモリで受け取り(連番PNGと同じ経路)、RGBA のまま ffmpeg の標準入力へ順に流す。
//! 形式ごとのフィルターとコーデックの引数は formats.rs が決める。

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::ChildStdin;
use std::sync::{Arc, Mutex};

use ffmpeg_sidecar::child::FfmpegChild;
use ffmpeg_sidecar::command::FfmpegCommand;

/// ffmpeg.exe の場所。環境変数 SB_FFMPEG、実行ファイルの隣の ffmpeg/、開発中はリポジトリの .tools/ffmpeg/(tools/fetch-ffmpeg.sh で取る)
pub fn path() -> Option<PathBuf> {
    tool("ffmpeg.exe")
}

/// ffprobe.exe の場所(ffmpeg と同じ所)
pub fn probe_path() -> Option<PathBuf> {
    tool("ffprobe.exe")
}

fn tool(name: &str) -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SB_FFMPEG") {
        let p = PathBuf::from(p);
        let c = if p.is_dir() { p.join(name) } else { p.with_file_name(name) };
        if c.is_file() {
            return Some(c);
        }
    }
    if let Some(c) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("ffmpeg").join(name))) {
        if c.is_file() {
            return Some(c);
        }
    }
    // 開発中: .tools/ffmpeg/<版>/bin/ のうち名前が一番後のもの
    let dir = crate::workspace::repo_dir().join(".tools").join("ffmpeg");
    let mut found: Vec<PathBuf> = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path().join("bin").join(name)).filter(|p| p.is_file()).collect();
    found.sort();
    found.pop()
}

pub struct Encoder {
    child: FfmpegChild,
    stdin: Option<ChildStdin>,
    /// ffmpeg の標準エラーの最後の数十行(失敗したときに見せる)
    log: Arc<Mutex<VecDeque<String>>>,
}

/// 標準入力から流す映像(生の RGBA)
pub struct Input {
    pub size: (u32, u32),
    pub fps: [u32; 2],
    /// 8 なら rgba、16 なら rgba64le(リトルエンディアン)で受け取る
    pub depth: u8,
}

/// コーデックごとのエンコーダーの候補(名前、8bit の形、10bit の形)。前から順に試す。
/// 名前があっても GPU やドライバーが対応していないと使えないので、実際の大きさで数フレーム書いて確かめる
const ENCODERS: [(&str, &[(&str, &str, Option<&str>)]); 3] = [
    ("h264", &[("h264_nvenc", "yuv420p", None), ("h264_qsv", "nv12", None), ("h264_amf", "nv12", None), ("h264_mf", "nv12", None), ("libopenh264", "yuv420p", None)]),
    ("h265", &[("hevc_nvenc", "yuv420p", Some("p010le")), ("hevc_qsv", "nv12", Some("p010le")), ("hevc_amf", "nv12", Some("p010le")), ("hevc_mf", "nv12", None), ("libkvazaar", "yuv420p", None)]),
    ("av1", &[("av1_nvenc", "yuv420p", Some("p010le")), ("av1_qsv", "nv12", Some("p010le")), ("av1_amf", "nv12", Some("p010le")), ("libsvtav1", "yuv420p", Some("yuv420p10le"))]),
];

type Picked = std::collections::HashMap<(String, bool, (u32, u32)), Option<(&'static str, &'static str)>>;

/// この PC で使えるエンコーダーと、渡すピクセルの形。結果は覚えておく
pub fn pick_encoder(codec: &str, ten_bit: bool, size: (u32, u32)) -> Result<(&'static str, &'static str), String> {
    static CACHE: Mutex<Option<Picked>> = Mutex::new(None);
    let key = (codec.to_string(), ten_bit, size);
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_default();
    if !cache.contains_key(&key) {
        let list = ENCODERS.iter().find(|e| e.0 == codec).map(|e| e.1).unwrap_or_default();
        let found = list.iter().filter_map(|&(name, eight, ten)| Some((name, if ten_bit { ten? } else { eight }))).find(|(name, fmt)| works(name, fmt, size));
        cache.insert(key.clone(), found);
    }
    cache[&key].ok_or(format!("{}×{} を {codec}{} でエンコードできない(この PC で使えるエンコーダーがない)", size.0, size.1, if ten_bit { " 10bit" } else { "" }))
}

fn works(name: &str, fmt: &str, size: (u32, u32)) -> bool {
    use std::os::windows::process::CommandExt;
    let Some(bin) = path() else { return false };
    std::process::Command::new(bin)
        .args(["-v", "error", "-f", "lavfi", "-i", &format!("color=c=gray:s={}x{}:r=30", size.0, size.1), "-frames:v", "3", "-vf", &format!("format={fmt}"), "-c:v", name, "-b:v", "2M", "-f", "null", "-"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .status()
        .is_ok_and(|s| s.success())
}

impl Encoder {
    /// 書き始める。audio は 48kHz ステレオの f32 LE(ミックス済み)のファイル、args は映像と音声のコーデックと出力形式
    pub fn start(video: Option<Input>, audio: Option<&Path>, args: &[String], out: &Path) -> Result<Self, String> {
        let bin = path().ok_or("ffmpeg が見つからない(tools/fetch-ffmpeg.sh で .tools/ffmpeg/ に取るか、SB_FFMPEG で場所を指定する)")?;
        let mut cmd = FfmpegCommand::new_with_path(bin);
        cmd.hide_banner().args(["-loglevel", "error", "-nostats"]);
        if let Some(v) = &video {
            cmd.args(["-f", "rawvideo", "-pix_fmt", if v.depth == 16 { "rgba64le" } else { "rgba" }]);
            cmd.args(["-s", &format!("{}x{}", v.size.0, v.size.1), "-framerate", &format!("{}/{}", v.fps[0], v.fps[1])]);
            cmd.args(["-i", "pipe:0"]);
        }
        if let Some(a) = audio {
            cmd.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"]).arg(a);
        }
        if video.is_some() {
            cmd.args(["-map", "0:v"]);
        }
        if audio.is_some() {
            cmd.args(["-map", if video.is_some() { "1:a" } else { "0:a" }]);
        }
        cmd.args(args).arg("-y").arg(out);
        let mut child = cmd.spawn().map_err(|e| format!("ffmpeg を起動できない: {e}"))?;
        let stdin = child.take_stdin();
        let log = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(err) = child.take_stderr() {
            let log = log.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let mut l = log.lock().unwrap();
                    l.push_back(line);
                    if l.len() > 40 {
                        l.pop_front();
                    }
                }
            });
        }
        // 標準出力は使わない(出力はファイル)。読まずに閉じる
        drop(child.take_stdout());
        Ok(Encoder { child, stdin, log })
    }

    pub fn write(&mut self, frame: &[u8]) -> Result<(), String> {
        let w = self.stdin.as_mut().ok_or("ffmpeg の入力が閉じている")?;
        w.write_all(frame).map_err(|e| format!("ffmpeg に渡せない: {e}。{}", self.tail()))
    }

    fn tail(&self) -> String {
        self.log.lock().unwrap().iter().cloned().collect::<Vec<_>>().join(" / ")
    }

    /// 入力を閉じて終わるのを待つ
    pub fn finish(mut self) -> Result<(), String> {
        drop(self.stdin.take());
        let st = self.child.wait().map_err(|e| e.to_string())?;
        if st.success() {
            Ok(())
        } else {
            Err(format!("ffmpeg が失敗した({st}): {}", self.tail()))
        }
    }

    pub fn kill(mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
