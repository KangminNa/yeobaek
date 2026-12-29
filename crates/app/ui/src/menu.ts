// 메뉴: 막대에는 "저장됨"과 "메뉴"만 두고 나머지는 여기에 있다. 여백에 보일 것을 켜고 끄는 단추는 눌러도 메뉴가 닫히지 않는다.

import { $ } from "./desk";

/** `closed`는 Esc로 닫았을 때 초점이 갈 곳 */
export function createMenu(closed: () => void) {
  const menu = $("menu");
  const button = $("menu-open");

  function set(on: boolean) {
    menu.hidden = !on;
    button.setAttribute("aria-expanded", String(on));
    if (!on) $("new-form").hidden = true;
  }

  button.addEventListener("click", () => {
    set(menu.hidden);
    if (!menu.hidden) menu.querySelector("button")!.focus();
  });
  menu.addEventListener("click", (e) => {
    const b = (e.target as Element).closest("button");
    if (b && !b.matches("#new, .switch, [type=submit]")) set(false);
  });
  menu.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || e.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    set(false);
    closed();
  });
  document.addEventListener("pointerdown", (e) => {
    if (!menu.hidden && !menu.contains(e.target as Node) && !button.contains(e.target as Node)) set(false);
  });

  return { close: () => set(false) };
}
