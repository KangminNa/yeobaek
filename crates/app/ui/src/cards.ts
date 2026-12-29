// "모은 것": 카드 치우기와 되돌리기, 새로 온 카드 알리기.
// 새것은 글을 연 뒤에 온 카드다. 본 새것의 표시는 다음 자료가 올 때 뗀다(보자마자 떼면 무엇이 새것인지 알 수 없다).

import * as backend from "./backend";
import { $, type Desk } from "./desk";
import { renderCards } from "./panel";

export function createCards(d: Desk, show: (cards: backend.Card[], predictions: backend.PredictView) => void) {
  const panel = $("panel");
  const side = $("side");
  const jump = $("cards-new");
  /** 이 글에서 그린 적 있는 카드. 글을 막 열었으면 없음 */
  let known: Set<string> | null = null;
  /** "새것"이라고 적은 카드와, 그 가운데 아직 화면에 보이지 않은 카드 */
  let fresh = new Set<string>();
  let unseen = new Set<string>();

  const li = (id: string) => [...$("cards").querySelectorAll<HTMLElement>(".card")].find((c) => c.dataset.id === id);
  const firstUnseen = () => [...$("cards").querySelectorAll<HTMLElement>(".card")].find((c) => unseen.has(c.dataset.id!));

  function count() {
    jump.hidden = unseen.size === 0;
    jump.textContent = `새 자료 ${unseen.size}개 보기`;
  }

  // 가장자리에 걸친 것은 본 것이 아니다
  const eye = new IntersectionObserver(
    (seen) => {
      for (const e of seen) if (e.isIntersecting) unseen.delete((e.target as HTMLElement).dataset.id!);
      count();
    },
    { root: side, rootMargin: "-40px 0px" },
  );

  /** desk.paint 안에서 부른다 */
  function draw(cards: backend.Card[]) {
    const here = new Set(cards.filter((c) => c.status !== "bad").map((c) => c.id));
    const came = known ? [...here].filter((id) => !known!.has(id)) : [];
    if (came.length) fresh = new Set([...unseen, ...came]);
    for (const id of came) unseen.add(id);
    unseen = new Set([...unseen].filter((id) => here.has(id)));
    known = new Set([...(known ?? []), ...cards.map((c) => c.id)]);
    renderCards($("cards"), $("cards-off") as HTMLDetailsElement, cards);
    eye.disconnect();
    for (const c of $("cards").querySelectorAll<HTMLElement>(".card")) {
      c.querySelector<HTMLElement>(".fresh")!.hidden = !fresh.has(c.dataset.id!);
      if (unseen.has(c.dataset.id!)) eye.observe(c); // 보이는지는 곧 알려 온다
    }
    if (!unseen.size) count();
  }

  /** 카드를 치우거나 되돌린다. 치운 자리에는 다음 카드가 온다 */
  async function setOff(from: HTMLElement, id: string, off: boolean) {
    const seq = d.seq();
    const list = from.parentElement!;
    const at = [...list.children].indexOf(from);
    const focused = from.contains(document.activeElement);
    try {
      const [cards, predictions] = await backend.setCardOff(id, off);
      if (seq !== d.seq()) return;
      show(cards, predictions);
    } catch (e) {
      return d.notice(`${off ? "치우지" : "되돌리지"} 못했습니다: ${e}`);
    }
    const next = list.isConnected ? ((list.children[at] ?? list.lastElementChild) as HTMLElement | null) : null;
    if (off && next && next.getBoundingClientRect().top < side.getBoundingClientRect().top) next.scrollIntoView({ block: "start" });
    if (!focused || panel.contains(document.activeElement)) return;
    const to = next?.querySelector<HTMLElement>(".more[open] .card-dismiss, .more:not([open]) > summary, .card-back") ?? $("cards-off").querySelector<HTMLElement>("summary");
    (to?.getClientRects().length ? to : panel).focus({ preventScroll: true });
  }

  panel.addEventListener("click", (e) => {
    const btn = (e.target as HTMLElement).closest?.(".card-dismiss, .card-back");
    const row = btn?.closest<HTMLElement>("li");
    if (btn && row) void setOff(row, row.dataset.id!, btn.classList.contains("card-dismiss"));
  });
  jump.addEventListener("click", () => firstUnseen()?.scrollIntoView({ block: "start" }));

  return {
    draw,
    /** 다른 글을 열었다. 앞 글의 줄과 번호가 같을 수 있어 비운다 */
    clear() {
      known = null;
      fresh = new Set();
      unseen = new Set();
      eye.disconnect();
      count();
      $("cards").replaceChildren();
      const off = $("cards-off") as HTMLDetailsElement;
      off.open = false;
      off.hidden = true;
    },
    /** 그 카드를 보인다(추천의 근거에서). 치운 것이면 접어 둔 곳을 편다. 없으면 거짓 */
    reveal(id: string): boolean {
      const off = $("cards-off") as HTMLDetailsElement;
      const gone = [...off.querySelectorAll<HTMLElement>(".card-off")].find((c) => c.dataset.id === id);
      const card = li(id) ?? gone;
      if (!card) return false;
      if (card === gone) off.open = true;
      for (const c of panel.querySelectorAll(".card.picked, .card-off.picked")) c.classList.remove("picked");
      card.classList.add("picked");
      card.scrollIntoView({ block: "nearest" });
      return true;
    },
  };
}
