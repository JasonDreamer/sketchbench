// HTML レンダラー。スケッチは g(普通の div)に要素と CSS を置き、draw で時刻 t の状態にする。
// 画像にする方法は2つ。
//   1. HTML-in-Canvas(drawElementImage): 要素を canvas の子に置き、paint イベントの中で描く
//   2. SVG の foreignObject: 1 が使えないとき。SVG の中から外のファイルは読めないので、画像とフォントを data URL にして埋め込む
// CSS アニメーションは仮想時計に従わないので、毎フレーム止めて currentTime を t に合わせる。

import { real } from "./clock.js";
import type { FrameInfo, Renderer } from "./renderers.js";

/** assets.font で読んだフォント(foreignObject に埋め込むときに要る) */
const fonts = new Map<string, string>();
export function registerFont(family: string, url: string) {
  fonts.set(family, url);
}

/** paint を待つ上限(ms)。ウィンドウが隠れていると paint が来ない */
const PAINT_TIMEOUT = 1000;

export function createHtml(w: number, h: number): Renderer {
  const holder = document.createElement("div");
  holder.style.cssText = "position:fixed;left:0;top:0;opacity:0;pointer-events:none;z-index:-1";
  const canvas = document.createElement("canvas") as any;
  canvas.width = w;
  canvas.height = h;
  canvas.style.cssText = `display:block;width:${w}px;height:${h}px`;
  // 子を描けるようにする指定。名前は Chromium の版で変わったので両方付ける
  canvas.setAttribute("content", "drawable");
  canvas.setAttribute("layoutsubtree", "");
  const root = document.createElement("div");
  root.setAttribute("drawable", "");
  root.style.cssText = `position:relative;width:${w}px;height:${h}px;overflow:hidden`;
  canvas.appendChild(root);
  holder.appendChild(canvas);
  document.body.appendChild(holder);
  // GPU で描くと、遠近をかけた文字の端が描く順番で1階調ほど変わった。CPU で描けば毎回同じになる
  const ctx = canvas.getContext("2d", { alpha: true, willReadFrequently: true })!;
  const native = typeof ctx.drawElementImage === "function" && typeof canvas.requestPaint === "function";

  /** 見つけたアニメーション。終わったものは getAnimations() に出なくなるので、戻すシークのために覚えておく */
  const known = new Set<Animation>();
  const seekAnimations = (t: number) => {
    for (const a of root.getAnimations({ subtree: true })) {
      // トランジションは「いつ変わったか」で決まり、時刻 t だけからは決まらないので、すぐ終わらせる
      if (typeof CSSTransition !== "undefined" && a instanceof CSSTransition) a.finish();
      else known.add(a);
    }
    for (const a of known) {
      const target = (a.effect as KeyframeEffect | null)?.target;
      if (!target || !root.contains(target)) {
        known.delete(a);
        continue;
      }
      a.pause();
      a.currentTime = t * 1000;
    }
  };

  let first = true;
  const waitAssets = async () => {
    const jobs: Promise<unknown>[] = [];
    for (const img of root.querySelectorAll("img")) if (!img.complete) jobs.push(img.decode().catch(() => {}));
    if (first) {
      // <link> の CSS と、CSS の背景画像は、最初のフレームの前に読み終えておく
      for (const l of root.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')) {
        if (!l.sheet) jobs.push(new Promise((r) => { l.addEventListener("load", r, { once: true }); l.addEventListener("error", r, { once: true }); }));
      }
      await Promise.all(jobs);
      const urls = new Set<string>();
      for (const el of [root, ...root.querySelectorAll("*")]) {
        for (const pseudo of [null, "::before", "::after"]) {
          const s = getComputedStyle(el, pseudo);
          for (const v of [s.backgroundImage, s.maskImage, s.borderImageSource, s.listStyleImage, s.content]) for (const u of urlsIn(v)) urls.add(u);
        }
      }
      for (const u of urls) {
        const i = new Image();
        i.src = u;
        jobs.push(i.decode().catch(() => {}));
      }
      first = false;
    }
    await Promise.all(jobs);
    await document.fonts.ready;
  };

  /** 次の paint で描く。来なければ false */
  const drawNative = () => new Promise<boolean>((resolve, reject) => {
    const onPaint = () => {
      real.clearTimeout(timer);
      try {
        ctx.clearRect(0, 0, w, h);
        ctx.drawElementImage(root, 0, 0);
        resolve(true);
      } catch (e) {
        reject(e);
      }
    };
    const timer = real.setTimeout(() => {
      canvas.removeEventListener("paint", onPaint);
      resolve(false);
    }, PAINT_TIMEOUT);
    canvas.addEventListener("paint", onPaint, { once: true });
    canvas.requestPaint();
  });

  return {
    kind: "html", canvas, g: root,
    async frame(draw, info: FrameInfo) {
      await draw();
      await waitAssets();
      seekAnimations(info.t);
      if (native && !document.hidden && (await drawNative())) return;
      const img = await toImage(root, w, h, known);
      ctx.clearRect(0, 0, w, h);
      ctx.drawImage(img, 0, 0);
    },
    dispose() {
      known.clear();
      holder.remove();
    },
  };
}

// ---------------------------------------------------------------- foreignObject

const URL_RE = /url\(\s*(?:"([^"]*)"|'([^']*)'|([^)\s]*))\s*\)/g;

function urlsIn(css: string): string[] {
  return [...(css ?? "").matchAll(URL_RE)].map((m) => m[1] ?? m[2] ?? m[3]).filter((u) => u && !u.startsWith("data:") && !u.startsWith("#"));
}

const dataUrls = new Map<string, Promise<string>>();
function dataUrl(url: string): Promise<string> {
  let p = dataUrls.get(url);
  if (!p) {
    p = fetch(url).then((r) => {
      if (!r.ok) throw new Error(`${url}: ${r.status}`);
      return r.blob();
    }).then((b) => new Promise<string>((res, rej) => {
      const fr = new FileReader();
      fr.onload = () => res(fr.result as string);
      fr.onerror = () => rej(fr.error);
      fr.readAsDataURL(b);
    }));
    dataUrls.set(url, p);
  }
  return p;
}

async function embedUrls(css: string, base: string): Promise<string> {
  const map = new Map<string, string>();
  for (const u of new Set(urlsIn(css))) map.set(u, await dataUrl(new URL(u, base).href).catch(() => u));
  return css.replace(URL_RE, (all, a, b, c) => {
    const v = map.get(a ?? b ?? c);
    return v ? `url("${v}")` : all;
  });
}

async function cssOf(sheet: CSSStyleSheet): Promise<string> {
  let out = "";
  for (const r of sheet.cssRules) {
    if (r instanceof CSSImportRule) out += r.styleSheet ? await cssOf(r.styleSheet) : "";
    else out += r.cssText + "\n";
  }
  return embedUrls(out, sheet.href ?? document.baseURI);
}

async function toImage(root: HTMLElement, w: number, h: number, animations: Set<Animation>): Promise<HTMLImageElement> {
  const clone = root.cloneNode(true) as HTMLElement;
  const from = [root, ...root.querySelectorAll<HTMLElement>("*")];
  const to = [clone, ...clone.querySelectorAll<HTMLElement>("*")];
  // SVG の中ではアニメーションが最初から始まるので、止めた時点の値を直接書く
  for (const a of animations) {
    const fx = a.effect as KeyframeEffect;
    const i = from.indexOf(fx.target as HTMLElement);
    if (i < 0 || fx.pseudoElement) continue;
    const cs = getComputedStyle(from[i]) as any;
    for (const k of fx.getKeyframes()) {
      for (const prop of Object.keys(k)) if (!["offset", "easing", "composite", "computedOffset"].includes(prop)) (to[i].style as any)[prop] = cs[prop];
    }
  }
  let css = "* { animation: none !important; transition: none !important; }\n";
  for (const [family, url] of fonts) css += `@font-face { font-family: ${JSON.stringify(family)}; src: url("${await dataUrl(url).catch(() => url)}"); }\n`;
  for (let i = 0; i < from.length; i++) {
    const a = from[i], b = to[i];
    if (a instanceof HTMLStyleElement || (a instanceof HTMLLinkElement && a.rel === "stylesheet")) {
      if (a.sheet) css += await cssOf(a.sheet);
      b.remove();
    } else if (a instanceof HTMLImageElement) {
      b.removeAttribute("srcset");
      if (a.currentSrc) b.setAttribute("src", await dataUrl(a.currentSrc).catch(() => a.currentSrc));
    } else if (a instanceof HTMLCanvasElement) {
      const img = document.createElement("img");
      img.src = a.toDataURL();
      img.style.cssText = `${a.style.cssText};width:${a.clientWidth}px;height:${a.clientHeight}px`;
      img.className = a.className;
      b.replaceWith(img);
    }
    const inline = b.getAttribute("style");
    if (inline && urlsIn(inline).length) b.setAttribute("style", await embedUrls(inline, document.baseURI));
  }
  const style = document.createElement("style");
  style.textContent = css;
  clone.prepend(style);
  const xml = new XMLSerializer().serializeToString(clone);
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}"><foreignObject x="0" y="0" width="${w}" height="${h}">${xml}</foreignObject></svg>`;
  const img = new Image();
  // blob URL だと canvas が読めなくなるので data URL にする(フェーズ0)
  img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  await img.decode();
  return img;
}
