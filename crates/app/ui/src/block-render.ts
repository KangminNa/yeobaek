// 블록 그리기: 도표(SVG), 표, 인용. 두뇌는 데이터와 명세만 내고, 그리는 것은 여기다.
// 데이터는 근거 확인을 지난 것이지만 글은 여전히 모델과 자료에서 왔으므로 늘 textContent로만 넣는다(innerHTML 없음).
// 꾸밈 없이: 검정과 회색, 애니메이션 없음.

import { type BlockData, type BlockKind, KIND_TEXT } from "./backend";
import { aiName } from "./ai";

const SVG = "http://www.w3.org/2000/svg";

export const KIND_NAME: Record<BlockKind, string> = KIND_TEXT;

/** 칸의 값: 숫자가 꼭 하나 있으면 그 값("23.5%", "1,234명"). 앱(`block::value_of`)과 같은 규칙 */
export function valueOf(cell: string): number | null {
  const re = /[-\u2212\u2013]?(?:\d{1,3}(?:,\d{3})+(?:\.\d+)?|\d+(?:\.\d+)?)/g;
  const found: string[] = [];
  for (const m of cell.matchAll(re)) {
    const prev = cell.slice(0, m.index).slice(-1);
    // 앞이 글자·숫자면 부호가 아니라 이음표(2019-2023)
    const joined = /[\p{L}\p{N}]/u.test(prev);
    const digits = m[0].replace(/^[-\u2212\u2013]/, "").replace(/,/g, "");
    found.push(/^[-\u2212\u2013]/.test(m[0]) && !joined ? `-${digits}` : digits);
  }
  const uniq = [...new Set(found)];
  return uniq.length === 1 ? Number(uniq[0]) : null;
}

function svg(tag: string, attrs: Record<string, string | number>, text?: string): SVGElement {
  const n = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
  if (text !== undefined) n.textContent = text;
  return n;
}

function html(tag: string, cls: string, text?: string): HTMLElement {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text !== undefined) n.textContent = text;
  return n;
}

const W = 560;
const H = 260;
const PAD = { left: 52, right: 12, top: 12, bottom: 40 };

/** 세로축 눈금: 선형은 0부터 딱 떨어지는 간격(1, 2, 2.5, 5 × 10ⁿ)으로 넷 남짓, 로그는 10의 거듭제곱 */
export function ticks(lo: number, hi: number, log: boolean): number[] {
  if (log) {
    const out: number[] = [];
    for (let p = Math.floor(Math.log10(lo)); p <= Math.ceil(Math.log10(hi)); p++) out.push(10 ** p);
    return out;
  }
  const raw = hi / 4;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = ([1, 2, 2.5, 5, 10].find((m) => m * mag >= raw) ?? 10) * mag;
  const out: number[] = [];
  for (let v = 0; v < hi + step - 1e-9; v += step) out.push(Number(v.toPrecision(12)));
  return out;
}

function label(n: number): string {
  return Number.isInteger(n) ? n.toLocaleString("ko-KR") : n.toLocaleString("ko-KR", { maximumFractionDigits: 2 });
}

export function renderChart(d: BlockData): SVGElement {
  const spec = d.chart!;
  const cats = d.rows.map((r) => r[spec.x] ?? "");
  const series = spec.y.map((y) => d.rows.map((r) => valueOf(r[y] ?? "") ?? 0));
  const all = series.flat();
  const log = spec.log && all.every((v) => v > 0);
  const t = ticks(log ? Math.min(...all) : 0, Math.max(1e-9, ...all), log);
  const lo = log ? t[0] : 0;
  const hi = t[t.length - 1] || 1;
  const plotW = W - PAD.left - PAD.right;
  const plotH = H - PAD.top - PAD.bottom;
  const yOf = (v: number) =>
    PAD.top + plotH - (log ? (Math.log10(v) - Math.log10(lo)) / (Math.log10(hi) - Math.log10(lo) || 1) : (v - lo) / (hi - lo)) * plotH;
  const band = plotW / Math.max(1, cats.length);
  const xOf = (i: number) => PAD.left + band * i + band / 2;

  const root = svg("svg", { viewBox: `0 0 ${W} ${H}`, class: `blk-chart ${spec.type}`, role: "img" });
  root.appendChild(svg("title", {}, d.title || "도표"));
  for (const v of t) {
    const y = yOf(v);
    root.appendChild(svg("line", { x1: PAD.left, x2: W - PAD.right, y1: y, y2: y, class: "grid" }));
    root.appendChild(svg("text", { x: PAD.left - 6, y: y + 4, "text-anchor": "end", class: "tick" }, label(v)));
  }
  cats.forEach((c, i) => {
    const short = c.length > 10 ? `${c.slice(0, 9)}…` : c;
    root.appendChild(svg("text", { x: xOf(i), y: H - PAD.bottom + 16, "text-anchor": "middle", class: "tick" }, short));
  });
  const base = yOf(lo);
  series.forEach((vals, s) => {
    const cls = `s${s % 4}`;
    if (spec.type === "bar") {
      const w = (band * 0.7) / series.length;
      vals.forEach((v, i) => {
        const x = PAD.left + band * i + band * 0.15 + w * s;
        const y = yOf(v);
        const r = svg("rect", { x, y, width: Math.max(1, w - 2), height: Math.max(0, base - y), class: `bar ${cls}` });
        r.appendChild(svg("title", {}, `${cats[i]}: ${d.rows[i][spec.y[s]]}`));
        root.appendChild(r);
      });
    } else {
      const pts = vals.map((v, i) => `${xOf(i)},${yOf(v)}`).join(" ");
      root.appendChild(svg("polyline", { points: pts, class: `line ${cls}` }));
      vals.forEach((v, i) => {
        const dot = svg("circle", { cx: xOf(i), cy: yOf(v), r: 3, class: `dot ${cls}` });
        dot.appendChild(svg("title", {}, `${cats[i]}: ${d.rows[i][spec.y[s]]}`));
        root.appendChild(dot);
      });
    }
  });
  root.appendChild(svg("line", { x1: PAD.left, x2: W - PAD.right, y1: base, y2: base, class: "axis" }));
  // 계열 이름(둘 이상일 때)과 세로축 이름
  if (spec.y.length > 1) {
    spec.y.forEach((y, s) => {
      const x = PAD.left + s * 110;
      root.appendChild(svg("rect", { x, y: H - 14, width: 10, height: 10, class: `bar s${s % 4}` }));
      root.appendChild(svg("text", { x: x + 14, y: H - 5, class: "tick" }, d.columns[y]));
    });
  } else {
    root.appendChild(svg("text", { x: PAD.left, y: H - 5, class: "tick" }, `${d.columns[spec.y[0]]}${log ? " (로그)" : ""}`));
  }
  return root;
}

export function renderTable(d: BlockData): HTMLElement {
  const table = html("table", "blk-table");
  const head = table.appendChild(html("thead", "")).appendChild(html("tr", ""));
  for (const c of d.columns) head.appendChild(html("th", "", c));
  const body = table.appendChild(html("tbody", ""));
  d.rows.forEach((r) => {
    const tr = body.appendChild(html("tr", ""));
    for (const c of r) tr.appendChild(html("td", valueOf(c) !== null ? "num" : "", c));
  });
  return table;
}

/** 그림으로 넣을 수 있는 주소: 앱이 확인한 그림 종류의 data: 주소만(SVG·외부 주소는 안 된다) */
export function isPictureUrl(s: string | null): s is string {
  return !!s && /^data:image\/(png|jpeg|webp);base64,[A-Za-z0-9+/]+=*$/.test(s);
}

/** 사진: 그림과 "AI가 만든 그림" 표시(뗄 수 없다). 그림은 앱이 확인한 data: 주소만 받는다 */
export function renderPhoto(d: BlockData, image: string | null): HTMLElement {
  const fig = html("figure", "blk-photo");
  if (isPictureUrl(image)) {
    const img = document.createElement("img");
    img.src = image;
    img.alt = d.title;
    fig.appendChild(img);
  } else {
    fig.appendChild(html("p", "blk-missing", "그림 파일을 찾지 못했습니다"));
  }
  fig.appendChild(html("figcaption", "blk-ai", `AI가 만든 그림 · ${aiName(d.image?.model) || "모델 모름"}`));
  return fig;
}

/** 블록의 본체(제목, 그림·표·인용, 출처). 캡션과 상태는 부르는 쪽이 붙인다 */
export function renderBlockBody(d: BlockData, image: string | null = null): HTMLElement {
  const box = html("div", "blk-body");
  if (d.title && d.kind !== "photo") box.appendChild(html("p", "blk-title", d.title));
  if (d.kind === "photo") {
    box.appendChild(renderPhoto(d, image));
  } else if (d.kind === "quote" && d.quote) {
    box.appendChild(html("blockquote", "blk-quote", d.quote.text));
  } else if (d.kind === "chart" && d.chart) {
    box.appendChild(renderChart(d));
  } else {
    box.appendChild(renderTable(d));
  }
  if (d.sources.length) {
    const list = html("ol", "blk-sources");
    for (const s of d.sources) {
      const li = list.appendChild(html("li", ""));
      li.appendChild(html("span", "", s.title));
      if (s.locator !== s.title) li.appendChild(html("span", "url", ` ${s.locator}`));
    }
    box.appendChild(list);
  }
  return box;
}
