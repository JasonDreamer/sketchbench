#!/usr/bin/env bash
# ffmpeg の LGPL ビルド(BtbN/FFmpeg-Builds、Windows x64 静的)を .tools/ffmpeg/ に取る。
# GPL のエンコーダー(libx264 など)を含まないビルドを使う(design.md の「品質・安全性・配布」)。
# リリースの checksums.sha256 でハッシュを確かめてから展開する。
set -euo pipefail
TAG="autobuild-2026-12-06-12-40"
NAME="ffmpeg-n9.1-12-g79619c55e3-win64-lgpl-9.1"
BASE="https://github.com/BtbN/FFmpeg-Builds/releases/download/$TAG"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DL="$ROOT/.tools/download"
mkdir -p "$DL" "$ROOT/.tools/ffmpeg"
curl -fL -o "$DL/$NAME.zip" "$BASE/$NAME.zip"
curl -fL -o "$DL/checksums.sha256" "$BASE/checksums.sha256"
want="$(grep " $NAME.zip\$" "$DL/checksums.sha256" | cut -d' ' -f1)"
got="$(sha256sum "$DL/$NAME.zip" | cut -d' ' -f1)"
if [ -z "$want" ] || [ "$want" != "$got" ]; then
  echo "ハッシュが合わない(期待 $want、実際 $got)" >&2
  exit 1
fi
rm -rf "$ROOT/.tools/ffmpeg/$NAME"
unzip -q "$DL/$NAME.zip" -d "$ROOT/.tools/ffmpeg"
echo "$ROOT/.tools/ffmpeg/$NAME/bin/ffmpeg.exe"
