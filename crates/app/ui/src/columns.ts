// 본문 옆의 두 칸을 여닫고 글쇠로 오간다: AI가 추천 글을 쓰는 칸(#suggest-panel)과 정보 칸(#panel).
// 창이 넓으면 따로 여닫고, 좁으면 한 번에 하나만 보인다. 고른 것은 넓을 때와 좁을 때를 따로 이 컴퓨터에 남긴다.
// ⌘1 본문, ⌘2 추천 글, ⌘3 정보. 옆 칸에서 Esc를 누르면 본문으로 돌아간다. 이미 그 칸에 있으면 닫는다.

import { $, type Desk, MOD } from "./desk";

export type Side = "suggest-panel" | "panel";
const SIDES: Side[] = ["suggest-panel", "panel"];
const TOGGLE: Record<Side, string> = { "suggest-panel": "show-suggest", panel: "show-panel" };
const KEY = "yeobaek.columns";

export function createColumns(d: Desk) {
  const wide = matchMedia("(min-width: 1080px)");
  let kept: { wide: Side[]; narrow: Side | null } = { wide: SIDES, narrow: "suggest-panel" };
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "");
    kept = { wide: SIDES.filter((s) => v.wide.includes(s)), narrow: SIDES.find((s) => s === v.narrow) ?? null };
  } catch {
    // 처음이거나 읽지 못하면 기본값
  }

  const shown = (): Side[] => (wide.matches ? kept.wide : kept.narrow ? [kept.narrow] : []);

  function draw() {
    const on = shown();
    for (const s of SIDES) {
      const lost = !on.includes(s) && $(s).contains(document.activeElement);
      $(s).hidden = !on.includes(s);
      $(TOGGLE[s]).setAttribute("aria-pressed", String(on.includes(s)));
      if (lost) d.view.focus();
    }
  }

  function set(side: Side, on: boolean) {
    if (wide.matches) kept.wide = SIDES.filter((s) => (s === side ? on : kept.wide.includes(s)));
    else kept.narrow = on ? side : null;
    localStorage.setItem(KEY, JSON.stringify(kept));
    draw();
  }

  /** 닫혀 있으면 연다 */
  const show = (side: Side) => {
    if (!shown().includes(side)) set(side, true);
  };

  /** 그 칸으로 간다. 이미 그 칸에 있으면 닫고 본문으로 */
  function go(side: Side) {
    if ($(side).contains(document.activeElement)) return set(side, false);
    show(side);
    const first = (s: string) => $(side).querySelector<HTMLElement>(s);
    (first('#suggest > li > details[open] [data-act="insert"]') ?? first("#suggest-go:not([hidden])") ?? $(side)).focus();
  }

  for (const [i, s] of SIDES.entries()) {
    $(TOGGLE[s]).title = `${$(s).ariaLabel} 칸을 여닫습니다. ${MOD}${i + 2}: 이 칸으로 가기, 칸 안에서는 닫기`;
    $(TOGGLE[s]).addEventListener("click", () => set(s, !shown().includes(s)));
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
  wide.addEventListener("change", draw);
  draw();

  return { show };
}
