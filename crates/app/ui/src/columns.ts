// 옆 칸(오른쪽 반): 위에는 탭 하나(같이 쓰기, 대화, 이 글), 아래에는 자료 한 줄. 자료 줄을 누르면 칸의 아래 절반에 펴진다.
// 고른 탭, 펴 둔 자료, 접은 칸은 이 컴퓨터에 남는다. 쓰는 동안에도 비우지 않는다.
// ⌘1 본문, ⌘2 같이 쓰기, ⌘3 자료, ⌘4 대화, ⌘5 이 글. 이미 거기에 있으면 본문으로 돌아간다(자료는 접는다). Esc도 본문으로.

import { $, type Desk, MOD } from "./desk";

type Tab = "along" | "talk" | "info";
export type Side = Tab | "panel";
const TABS: Tab[] = ["along", "talk", "info"];
/** ⌘2부터 차례로 */
const KEYS: Side[] = ["along", "panel", "talk", "info"];
const KEY = "yeobaek.side";

export function createColumns(d: Desk) {
  let tab: Tab = "along";
  /** 옆 칸을 폈다 */
  let open = true;
  /** 자료를 폈다 */
  let drawer = false;
  /** 같이 쓰기를 켰다. 그러면 추천 글 대신 AI가 이어 쓰는 글이 보인다 */
  let beside = false;
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "");
    if (TABS.includes(v.tab)) tab = v.tab;
    open = v.open !== false;
    drawer = v.drawer === true;
  } catch {
    // 처음이거나 읽지 못하면 기본
  }
  let changed = () => {};

  function draw() {
    const lost = $("side").contains(document.activeElement);
    $("side").hidden = !open;
    for (const t of TABS) {
      $(t).hidden = t !== tab;
      const b = $(`tab-${t}`);
      b.setAttribute("aria-selected", String(t === tab));
      b.tabIndex = t === tab ? 0 : -1;
    }
    $("beside").hidden = !beside;
    // 숨은 추천 글은 저절로 추천도 쉰다(suggest.ts)
    $("suggest-panel").hidden = !open || tab !== "along" || beside;
    $("panel").hidden = !drawer;
    $("show-panel").setAttribute("aria-expanded", String(drawer));
    $("strip-do").textContent = drawer ? "접기" : "펴기";
    $("show-side").setAttribute("aria-expanded", String(open));
    $("show-side").textContent = open ? "옆 칸 접기" : "옆 칸 펴기";
    if (lost && !document.activeElement?.getClientRects().length) d.view.focus();
    changed();
  }

  function set(to: { tab?: Tab; open?: boolean; drawer?: boolean }) {
    tab = to.tab ?? tab;
    open = to.open ?? open;
    drawer = to.drawer ?? drawer;
    localStorage.setItem(KEY, JSON.stringify({ tab, open, drawer }));
    draw();
  }

  /** 보이게 한다 */
  const show = (side: Side) => set(side === "panel" ? { open: true, drawer: true } : { open: true, tab: side });

  /** 그리로 간다. 이미 거기에 있으면 본문으로 */
  function go(side: Side) {
    if ($(side).contains(document.activeElement)) {
      d.view.focus();
      if (side === "panel") set({ drawer: false });
      return;
    }
    show(side);
    const first = (s: string) => [...$(side).querySelectorAll<HTMLElement>(s)].find((e) => e.getClientRects().length);
    const to =
      side === "talk"
        ? first("#question")
        : side === "along"
          ? (first('#suggest > li > details[open] [data-act="insert"]') ?? first("#suggest-go:not([hidden])"))
          : undefined;
    (to ?? $(side)).focus({ preventScroll: !to });
  }

  for (const t of TABS) $(`tab-${t}`).addEventListener("click", () => set({ tab: t }));
  $("side").querySelector(".tabs")!.addEventListener("keydown", (e) => {
    const step = { ArrowLeft: -1, ArrowRight: 1 }[(e as KeyboardEvent).key];
    if (!step) return;
    e.preventDefault();
    set({ tab: TABS[(TABS.indexOf(tab) + step + TABS.length) % TABS.length] });
    $(`tab-${tab}`).focus();
  });
  $("show-panel").addEventListener("click", () => set({ drawer: !drawer }));
  $("show-side").addEventListener("click", () => set({ open: !open }));
  for (const [i, s] of KEYS.entries()) $(s === "panel" ? "show-panel" : `tab-${s}`).title = `${MOD}${i + 2}`;
  $("side").addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || e.isComposing || e.keyCode === 229 || e.defaultPrevented) return;
    e.preventDefault();
    d.view.focus();
  });
  window.addEventListener("keydown", (e) => {
    const n = ["Digit1", "Digit2", "Digit3", "Digit4", "Digit5"].indexOf(e.code); // 글자가 아니라 자리로 본다(자판 배열이 달라도 같게)
    if (n < 0 || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
    if (document.querySelector("main")!.inert) return; // 덮는 화면이 열려 있다
    e.preventDefault();
    if (n === 0) d.view.focus();
    else go(KEYS[n - 1]);
  });
  draw();

  return {
    show,
    /** 같이 쓰기를 켜고 껐다 */
    setBeside(on: boolean) {
      beside = on;
      draw();
    },
    /** AI가 쓰는 칸이 보이나. 안 보는 글에 하루 몫을 쓰지 않는다 */
    seesAlong: () => open && tab === "along",
    onChange(f: () => void) {
      changed = f;
    },
  };
}
