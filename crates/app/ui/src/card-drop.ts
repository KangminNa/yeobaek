// 끌어다 놓기(11-3): 패널의 카드를 본문의 문단 사이에 놓으면 표·도표·인용 블록이 된다.
// 카드는 원문 구절이 있을 때만 끌 수 있다. 놓을 자리는 블록 자리 줄 규칙과 같다(빈 줄이면 그 줄, 글이 있는 줄이면 그 뒤).
// 끄는 동안 놓일 자리에 가로줄을 보인다. 놓으면 종류를 고르는 작은 칸이 뜬다(구절에 숫자가 없으면 인용만이라 바로 만든다).
// 카드 글은 HTML로 넣지 않는다. 종류 칸은 글자만 쓴다.

import { type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

import type { BlockKind } from "./backend";

export const CARD_MIME = "application/x-yeobaek-card";

/** 끄는 카드: 번호와, 원문 구절에 숫자가 있는가(표·도표를 고를 수 있나) */
export interface DraggedCard {
  id: string;
  numbers: boolean;
}

export function encodeCard(c: DraggedCard): string {
  return JSON.stringify(c);
}

export function decodeCard(raw: string): DraggedCard | null {
  try {
    const v = JSON.parse(raw) as unknown;
    if (v && typeof v === "object" && typeof (v as DraggedCard).id === "string" && (v as DraggedCard).id) {
      return { id: (v as DraggedCard).id, numbers: (v as DraggedCard).numbers === true };
    }
  } catch {
    // 형식이 다르면 카드가 아니다
  }
  return null;
}

/** 고를 수 있는 종류, 먼저 보일 것부터 */
export function kindsFor(numbers: boolean): BlockKind[] {
  return numbers ? ["table", "chart", "quote"] : ["quote"];
}

const KIND_TEXT: Record<string, string> = { table: "표", chart: "도표", quote: "인용" };

const isCard = (e: DragEvent) => !!e.dataTransfer && Array.from(e.dataTransfer.types).includes(CARD_MIME);

/** 놓일 줄의 아래 끝(화면 좌표). 빈 줄이면 그 줄 위 */
function lineMark(view: EditorView, pos: number): { top: number; left: number; width: number } | null {
  const line = view.state.doc.lineAt(pos);
  const c = view.coordsAtPos(line.length === 0 ? line.from : line.to);
  const box = view.contentDOM.getBoundingClientRect();
  if (!c) return null;
  return { top: line.length === 0 ? c.top : c.bottom + 2, left: box.left, width: box.width };
}

/** 편집기에 끌어다 놓기를 붙인다. `drop`은 놓은 자리(문서 위치)와 화면 좌표를 받는다 */
export function cardDrop(drop: (card: DraggedCard, pos: number, x: number, y: number) => void): Extension {
  let bar: HTMLElement | null = null;
  const hide = () => {
    bar?.remove();
    bar = null;
  };
  // 카드는 패널에서 끌려 오므로 끝남도 편집기 밖에서 온다
  document.addEventListener("dragend", hide);
  const at = (view: EditorView, e: DragEvent) => view.posAtCoords({ x: e.clientX, y: e.clientY }) ?? view.state.doc.length;
  return EditorView.domEventHandlers({
    dragover(e, view) {
      if (!isCard(e)) return false;
      e.preventDefault();
      e.dataTransfer!.dropEffect = "copy";
      const m = lineMark(view, at(view, e));
      if (!m) return true;
      if (!bar) {
        bar = document.createElement("div");
        bar.className = "drop-line";
        document.body.append(bar);
      }
      bar.style.top = `${Math.round(m.top)}px`;
      bar.style.left = `${Math.round(m.left)}px`;
      bar.style.width = `${Math.round(m.width)}px`;
      return true;
    },
    dragleave(e, view) {
      // 편집기 밖으로 나갈 때만(안쪽 요소 사이를 지날 때도 불린다)
      if (!(e.relatedTarget instanceof Node) || !view.dom.contains(e.relatedTarget)) hide();
      return false;
    },
    drop(e, view) {
      if (!isCard(e)) return false;
      e.preventDefault();
      hide();
      const card = decodeCard(e.dataTransfer!.getData(CARD_MIME));
      if (card) drop(card, at(view, e), e.clientX, e.clientY);
      return true;
    },
  });
}

let menu: HTMLElement | null = null;

export function closeKindMenu() {
  menu?.remove();
  menu = null;
}

/** 놓은 자리 옆에 종류 칸을 띄운다. 고르면 `pick`, Esc나 바깥을 누르면 아무것도 하지 않는다 */
export function openKindMenu(x: number, y: number, kinds: BlockKind[], pick: (k: BlockKind) => void) {
  closeKindMenu();
  const from = document.activeElement;
  const box = document.createElement("div");
  box.className = "drop-menu";
  box.setAttribute("role", "menu");
  box.setAttribute("aria-label", "카드로 만들 블록");
  const label = document.createElement("span");
  label.className = "muted";
  label.textContent = "카드로";
  box.append(label);
  for (const k of kinds) {
    const b = document.createElement("button");
    b.type = "button";
    b.setAttribute("role", "menuitem");
    b.dataset.kind = k;
    b.textContent = KIND_TEXT[k] ?? k;
    b.addEventListener("click", () => {
      closeKindMenu();
      pick(k);
    });
    box.append(b);
  }
  box.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      closeKindMenu();
      if (from instanceof HTMLElement) from.focus();
    }
  });
  box.addEventListener("focusout", (e) => {
    if (menu === box && e.relatedTarget instanceof Node && !box.contains(e.relatedTarget)) closeKindMenu();
  });
  box.style.left = `${Math.round(Math.min(x, window.innerWidth - 220))}px`;
  box.style.top = `${Math.round(Math.min(y + 8, window.innerHeight - 60))}px`;
  document.body.append(box);
  menu = box;
  (box.querySelector("button") as HTMLButtonElement | null)?.focus();
  // 바깥을 누르면 닫는다(이번 놓기의 이벤트가 끝난 뒤부터)
  setTimeout(() => {
    const away = (e: MouseEvent) => {
      if (menu !== box) return document.removeEventListener("mousedown", away, true);
      if (!box.contains(e.target as Node)) {
        closeKindMenu();
        document.removeEventListener("mousedown", away, true);
      }
    };
    document.addEventListener("mousedown", away, true);
  });
}
