// 도표를 PNG로: 화면의 그리기(renderChart)를 그대로 써서 그린다. 변환이 파일과 블로그에 넣을 그림으로 쓴다.

import type { BlockData, BlockView } from "./backend";
import { renderChart } from "./block-render";

const W = 560;
const H = 260;
const SCALE = 2;

// style.css의 .blk-chart와 같은 모양. 떼어 낸 SVG에는 화면의 스타일이 오지 않아 안에 넣는다
const SHADE = ["#222", "#777", "#aaa", "#ccc"];
export const CHART_STYLE = [
  "text{fill:#6b6b6b;font:11px system-ui,sans-serif}",
  ".grid{stroke:#e2e2e2}.axis{stroke:#000}",
  ".line{fill:none;stroke-width:2}",
  ...SHADE.map((c, i) => `.bar.s${i},.dot.s${i}{fill:${c}}.line.s${i}{stroke:${c}}`),
].join("");

/** PNG의 base64(머리 없이) */
export async function chartPng(d: BlockData): Promise<string> {
  const svg = renderChart(d);
  svg.setAttribute("width", String(W * SCALE));
  svg.setAttribute("height", String(H * SCALE));
  const style = document.createElementNS("http://www.w3.org/2000/svg", "style");
  style.textContent = CHART_STYLE;
  svg.prepend(style);
  const img = new Image();
  await new Promise<void>((ok, no) => {
    img.onload = () => ok();
    img.onerror = () => no(new Error("도표를 그림으로 바꾸지 못했습니다"));
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(new XMLSerializer().serializeToString(svg))}`;
  });
  const canvas = document.createElement("canvas");
  canvas.width = W * SCALE;
  canvas.height = H * SCALE;
  const g = canvas.getContext("2d");
  if (!g) throw new Error("도표를 그림으로 바꾸지 못했습니다");
  g.fillStyle = "#fff"; // 어두운 배경의 블로그에서도 읽히게
  g.fillRect(0, 0, canvas.width, canvas.height);
  g.drawImage(img, 0, 0, canvas.width, canvas.height);
  return canvas.toDataURL("image/png").split(",")[1];
}

/** 도표 블록 번호 → PNG. 하나가 안 되어도 나머지는 준다. 빠진 도표는 앱이 빈칸으로 알린다 */
export async function chartPngs(blocks: BlockView[]): Promise<Record<number, string>> {
  const made: Record<number, string> = {};
  for (const b of blocks) {
    const png = await chartPng(b.data!).catch(() => null);
    if (png) made[b.id] = png;
  }
  return made;
}
