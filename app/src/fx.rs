//! エフェクトの棚(作業フォルダの effects/。アプリの初期化で組み込みのものが配られる)と、作品への追加。
//! エフェクトは ISF のフィルタ(image 型の inputImage を受ける shader.fs)。作品に足すときは作品の effects/<名前>/ に写し、
//! 作品のフォルダだけで書き出せるようにする(棚のものを後で直しても、作品の中のものは変わらない)。

use std::path::Path;

use serde_json::{json, Value};

/// 棚のエフェクトの一覧(名前・説明・入力)
pub fn library(ws: &Path) -> Value {
    let mut out = vec![];
    for e in std::fs::read_dir(ws.join("effects")).into_iter().flatten().flatten() {
        let f = e.path().join("shader.fs");
        let Ok(src) = std::fs::read_to_string(&f) else { continue };
        let Ok(meta) = isf::parse(&src) else { continue };
        let inputs: Vec<Value> = meta
            .inputs
            .iter()
            .filter(|i| !matches!(i.ty, isf::InputType::Image))
            .map(|i| json!({ "name": i.name }))
            .collect();
        out.push(json!({ "name": e.file_name().to_string_lossy(), "description": meta.description, "inputs": inputs }));
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    json!(out)
}

/// 棚のエフェクトを作品の effects/<名前>/ に写す(すでにあれば写さない)。作品の中のシェーダーの場所を返す
pub fn copy_into_work(ws: &Path, work_dir: &Path, name: &str) -> Result<String, String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("エフェクトの名前は英数字・-・_".into());
    }
    let rel = format!("effects/{name}");
    let dst = work_dir.join(&rel).join("shader.fs");
    if !dst.is_file() {
        let src = ws.join("effects").join(name).join("shader.fs");
        if !src.is_file() {
            return Err(format!("エフェクト {name} が棚(作業フォルダの effects/)にない"));
        }
        std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::copy(&src, &dst).map_err(|e| e.to_string())?;
    }
    Ok(rel)
}
