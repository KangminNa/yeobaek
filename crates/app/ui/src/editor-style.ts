// 쓰는 화면의 글씨(11-1): 글꼴, 크기, 줄 간격, 폭. 편집기에만 걸고(CSS 변수), 패널과 내보낼 글꼴과는 따로다.
// 값은 앱이 확인해 주지만 화면도 한 번 더 본다(CSS 값이 되므로).

import type { Editor } from "./backend";

export const DEFAULT_EDITOR: Editor = { font: "sans", size: 17, line_height: 1.9, width: 720 };

export const EDITOR_LIMITS = {
  size: [13, 28, 1],
  line_height: [1.2, 2.6, 0.05],
  width: [480, 1200, 20],
} as const;

/** 고를 수 있는 글꼴: 이름이 아니라 묶음(설치된 글꼴을 차례로 찾는다) */
export const FONT_PRESETS: Record<string, { label: string; stack: string }> = {
  sans: { label: "Pretendard", stack: 'Pretendard, system-ui, -apple-system, "Apple SD Gothic Neo", "Noto Sans KR", sans-serif' },
  serif: { label: "명조", stack: '"AppleMyungjo", "Noto Serif KR", "Nanum Myeongjo", "Batang", serif' },
  mono: { label: "고정폭", stack: 'ui-monospace, "D2Coding", "SF Mono", Menlo, Consolas, monospace' },
};

const FONT_NAME = /^[\p{L}\p{N} _-]{1,60}$/u;

/** 글꼴 값 → CSS font-family. 직접 적은 이름은 따옴표로 감싸고, 없으면 Pretendard로 */
export function fontStack(font: string): string {
  const preset = FONT_PRESETS[font];
  if (preset) return preset.stack;
  const name = font.trim();
  return FONT_NAME.test(name) ? `"${name}", ${FONT_PRESETS.sans.stack}` : FONT_PRESETS.sans.stack;
}

function num(v: unknown, [lo, hi]: readonly [number, number, number], fallback: number): number {
  return typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : fallback;
}

/** 이상한 값(빠진 칸, 범위 밖)은 기본값이나 끝값으로 */
export function normalize(e: Partial<Editor> | null | undefined): Editor {
  const d = DEFAULT_EDITOR;
  return {
    font: typeof e?.font === "string" && (FONT_PRESETS[e.font] || FONT_NAME.test(e.font.trim())) ? e.font.trim() : d.font,
    size: num(e?.size, EDITOR_LIMITS.size, d.size),
    line_height: num(e?.line_height, EDITOR_LIMITS.line_height, d.line_height),
    width: num(e?.width, EDITOR_LIMITS.width, d.width),
  };
}

/** 편집기에 건다 */
export function applyEditor(e: Partial<Editor> | null | undefined, root: HTMLElement = document.documentElement) {
  const v = normalize(e);
  root.style.setProperty("--edit-font", fontStack(v.font));
  root.style.setProperty("--edit-size", `${v.size}px`);
  root.style.setProperty("--edit-line", String(v.line_height));
  root.style.setProperty("--edit-width", `${v.width}px`);
}
