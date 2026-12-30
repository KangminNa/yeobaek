// 막대의 두 메뉴(글 목록, 메뉴): 단추를 누르면 펴지고, 고르거나 바깥을 누르거나 Esc를 누르면 닫힌다.

import { $ } from "./desk";

/** `closed`는 Esc로 닫았을 때 초점이 갈 곳, `opened`는 펼 때 할 일 */
export function createMenu(ids: { menu: string; button: string }, closed: () => void, opened: () => void = () => {}) {
  const menu = $(ids.menu);
  const button = $(ids.button);

  function set(on: boolean) {
    menu.hidden = !on;
    button.setAttribute("aria-expanded", String(on));
    for (const f of menu.querySelectorAll<HTMLElement>("form")) f.hidden = true;
  }

  button.addEventListener("click", () => {
    set(menu.hidden);
    if (menu.hidden) return;
    opened();
    [...menu.querySelectorAll("button")].find((b) => b.getClientRects().length)?.focus();
  });
  menu.addEventListener("click", (e) => {
    const b = (e.target as Element).closest("button");
    if (b && !b.matches("#new, [type=submit]")) set(false);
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
