// 歌声合成のファイルを読むだけのページ(app/src/vocal.rs が非表示のウィンドウで開く)。
// utaformatix-ts で UtaFormatix Data にして Rust コアへ返す。秒への変換や歌詞の整理は Rust 側で行う。

import { withRealTimers } from "./clock.js";
import { errorText, label, post, query, work } from "./bridge.js";

const PARSERS: Record<string, string> = {
  svp: "parseSvp", s5p: "parseS5p", vsqx: "parseVsqx", vpr: "parseVpr", vsq: "parseVsq", ustx: "parseUstx", ust: "parseUst",
  ccs: "parseCcs", tssln: "parseTssln", ppsf: "parsePpsf", dv: "parseDv", musicxml: "parseMusicXml",
};

/**
 * OpenUtau の版番号は "0.9.1" のように点が2つあることがあり、utaformatix-ts 0.4.1 は小数として読もうとして失敗する。
 * 「0.9」の形に直す(0.10 以降は小数にすると 0.1 と区別できないので 0.9 とみなす)
 */
function fixUstx(text: string): string {
  return text.replace(/^(ustx_version:\s*)["']?(\d+)\.(\d+)[\d.]*["']?/m, (_, head, major, minor) => `${head}${major}.${Math.min(9, Number(minor))}`);
}

export async function host() {
  const rel = query.get("file")!;
  const name = rel.slice(rel.lastIndexOf("/") + 1);
  const ext = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
  try {
    const text = await withRealTimers(async () => {
      const res = await fetch(`/work/${encodeURIComponent(work)}/files/${rel.split("/").map(encodeURIComponent).join("/")}`);
      if (!res.ok) throw new Error(`${rel} を開けない(${res.status})`);
      if (ext === "ufdata") return await res.text();
      // 配布物の mod.js は別のパッケージを読み込むので、1つにまとまっている core.js を直接使う
      const core: any = await import("/vendor/utaformatix.js" as string);
      const file = new File([ext === "ustx" ? fixUstx(await res.text()) : await res.arrayBuffer()], name);
      // 引数: 音の高さを読まない、音の高さを簡略化する、歌詞がない音符に入れる歌詞
      const project = await core[PARSERS[ext]](ext === "ust" ? [file] : file, new core.ImportParams(false, false, ""));
      return core.projectToUfData(project) as string;
    });
    await post(`/vocal/done?id=${label}`, text);
  } catch (e) {
    await post(`/vocal/fail?id=${label}`, errorText(e).split("\n")[0]);
  }
}
