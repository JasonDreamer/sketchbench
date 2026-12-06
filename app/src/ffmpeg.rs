//! ffmpeg(LGPLビルド)の場所と、ProRes 4444 の書き出し。起動とパイプは ffmpeg-sidecar(MIT)を使う。
//! フレームは書き出し用のWebViewから共有メモリで受け取り(連番PNGと同じ経路)、RGBA のまま ffmpeg の標準入力へ順に流す。
//! RGB から YUV への変換は ffmpeg の scale で BT.709・リミテッドレンジにし、色情報(原色・伝達特性・行列)も書く。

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

pub struct ProresSpec<'a> {
    pub out: &'a Path,
    pub width: u32,
    pub height: u32,
    pub fps: [u32; 2],
    /// 8 なら rgba、16 なら rgba64le(リトルエンディアン)で受け取る
    pub depth: u8,
    /// 48kHz ステレオの f32 LE(ミックス済み)のファイル。なければ音声なし
    pub audio: Option<&'a Path>,
}

impl Encoder {
    /// ProRes 4444(アルファ 16bit、yuva444p10le)の MOV を作り始める
    pub fn prores(s: &ProresSpec) -> Result<Self, String> {
        let bin = path().ok_or("ffmpeg が見つからない(tools/fetch-ffmpeg.sh で .tools/ffmpeg/ に取るか、SB_FFMPEG で場所を指定する)")?;
        let mut cmd = FfmpegCommand::new_with_path(bin);
        cmd.hide_banner().args(["-loglevel", "error", "-nostats"]);
        cmd.args(["-f", "rawvideo", "-pix_fmt", if s.depth == 16 { "rgba64le" } else { "rgba" }]);
        cmd.args(["-s", &format!("{}x{}", s.width, s.height), "-framerate", &format!("{}/{}", s.fps[0], s.fps[1])]);
        cmd.args(["-i", "pipe:0"]);
        if let Some(a) = s.audio {
            cmd.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"]).arg(a);
        }
        cmd.args(["-map", "0:v"]);
        if s.audio.is_some() {
            cmd.args(["-map", "1:a", "-c:a", "pcm_s24le"]);
        }
        // 色情報はフレームの値が優先されるので、setparams でフレームにも付ける(ffmpeg 9.1 で -color_primaries だけでは unknown になった)
        cmd.args(["-vf", "scale=out_color_matrix=bt709:out_range=limited,format=yuva444p10le,setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709"]);
        cmd.args(["-c:v", "prores_ks", "-profile:v", "4444", "-alpha_bits", "16", "-vendor", "apl0"]);
        cmd.args(["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv"]);
        cmd.args(["-f", "mov", "-y"]).arg(s.out);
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
