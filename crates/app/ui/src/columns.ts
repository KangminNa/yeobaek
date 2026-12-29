// 여백에 보일 것을 여닫고 글쇠로 오간다: AI의 추천 글(#suggest-panel)과 자료와 정보(#panel). 고른 것은 이 컴퓨터에 남긴다.
// ⌘1 본문, ⌘2 추천 글, ⌘3 자료와 정보. 거기서 Esc를 누르면 본문으로 돌아간다. 이미 거기에 있으면 닫는다.

import { $, type Desk, MOD } from "./desk";

export type Side = "suggest-panel" | "panel";
const SIDES: Side[] = ["suggest-panel", "panel"];
const TOGGLE: Record<Side, string> = { "suggest-panel": "show-suggest", panel: "show-panel" };
const KEY = "yeobaek.columns";

/** `wake`는 쓰는 동안 비워 둔 여백을 보인다 */
export function createColumns(d: Desk, wake: () => void) {
  let on = SIDES;
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "");
    const kept: unknown[] = Array.isArray(v) ? v : v.wide; // 예전 판은 넓은 창과 좁은 창을 따로 남겼다
    on = SIDES.filter((s) => kept.includes(s));
  } catch {
    // 처음이거나 읽지 못하면 둘 다
  }

  function draw() {
    $("side").hidden = !on.length;
    for (const s of SIDES) {
      const lost = !on.includes(s) && $(s).contains(document.activeElement);
      $(s).hidden = !on.includes(s);
      $(TOGGLE[s]).setAttribute("aria-pressed", String(on.includes(s)));
      if (lost) d.view.focus();
    }
  }

  function set(side: Side, open: boolean) {
    on = SIDES.filter((s) => (s === side ? open : on.includes(s)));
    localStorage.setItem(KEY, JSON.stringify(on));
    draw();
    wake();
  }

  /** 닫혀 있으면 연다 */
  function show(side: Side) {
    if (!on.includes(side)) set(side, true);
    else wake();
  }

  /** 그리로 간다. 이미 거기에 있으면 닫고 본문으로 */
  function go(side: Side) {
    if ($(side).contains(document.activeElement)) return set(side, false);
    show(side);
    const first = (s: string) => $(side).querySelector<HTMLElement>(s);
    const insert = first('#suggest > li > details[open] [data-act="insert"]') ?? first("#suggest-go:not([hidden])");
    if (insert) return insert.focus();
    // 묶음은 창보다 길 수 있다. 머리가 보이게 간다
    $(side).focus({ preventScroll: true });
    $(side).scrollIntoView({ block: "start" });
  }

  for (const [i, s] of SIDES.entries()) {
    $(TOGGLE[s]).title = `${MOD}${i + 2}: 이리로 가기, 여기에 있으면 닫기`;
    $(TOGGLE[s]).addEventListener("click", () => set(s, !on.includes(s)));
    $(s).addEventListener("keydown", (e) => {
      if (e.key !== "Escape" || e.isComposing || e.keyCode === 229 || e.defaultPrevented) return;
      e.preventDefault();
      d.view.focus();
    });
  }
  window.addEventListener("keydown", (e) => {
    const n = ["Digit1", "Digit2", "Digit3"].indexOf(e.code); // 글자가 아니라 자리로 본다(자판 배열이 달라도 같게)
    if (n < 0 || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
    if (document.querySelector("main")!.inert) return; // 덮는 화면이 열려 있다
    e.preventDefault();
    if (n === 0) d.view.focus();
    else go(SIDES[n - 1]);
  });
  draw();

  return { show };
}
