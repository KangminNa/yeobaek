// 옆 칸을 다시 그려도 읽던 것을 제자리에 둔다.
// WebKit에는 스크롤 고정(overflow-anchor)이 없어 직접 잰다.

/** 자식을 `nodes`로 맞춘다. 제자리에 있는 것은 건드리지 않는다 */
export function sync(parent: Element, nodes: Element[]) {
  for (const c of [...parent.children]) if (!nodes.includes(c)) c.remove();
  nodes.forEach((n, i) => parent.children[i] === n || parent.insertBefore(n, parent.children[i] ?? null));
}

/** 안의 첫 줄 자리. 줄 자신을 재면 맨 위에서 밀려날 때 생기는 여백만큼 글이 움직인다 */
function lineTop(e: Element): number {
  const first = e.firstElementChild;
  return (first?.getClientRects().length ? first : e).getBoundingClientRect().top;
}

/** `draw`로 그린 뒤, 읽던 것(`at`)이 옮겨 간 만큼 칸을 굴린다. 새로 그렸으면 `again`이 같은 것을 찾는다 */
export function hold(box: Element, at: Element | undefined, draw: () => void, again: () => Element | null | undefined) {
  const was = at ? lineTop(at) : 0;
  draw();
  const now = at?.isConnected ? at : at && again();
  if (now?.getClientRects().length) box.scrollTop += lineTop(now) - was;
}

const ITEMS = ".card, .prediction, .claim";

/** 자료(`box`)에서 읽던 것: 보이는 맨 위의 카드(예측 안의 카드면 그 카드), 없으면 보이는 맨 위의 묶음.
 * 낮은 칸을 끝까지 굴려 아래의 빈 곳만 보이면 마지막 묶음 */
export function reading(box: Element): HTMLElement | undefined {
  const edge = box.getBoundingClientRect();
  const seen = (sel: string) =>
    [...box.querySelectorAll<HTMLElement>(sel)].filter((e) => {
      const r = e.getBoundingClientRect();
      // 접힌 묶음 속의 것은 보이지 않아도 자리가 있다고 나올 수 있다
      return !e.closest("details:not([open])") && e.getClientRects().length && r.bottom > edge.top && r.top < edge.bottom;
    });
  const items = seen(ITEMS);
  return items.find((e) => !items.some((o) => o !== e && e.contains(o))) ?? seen("section")[0] ?? [...box.querySelectorAll<HTMLElement>("section:not([hidden])")].at(-1);
}

/** 새로 그린 뒤의 같은 것. 예측이 맞아 "모은 것"으로 옮겨 간 카드도 따라간다 */
export function same(box: Element, e: HTMLElement): HTMLElement | undefined {
  return [...box.querySelectorAll<HTMLElement>(ITEMS)].find(
    (o) => o.classList[0] === e.classList[0] && o.dataset.id === e.dataset.id && o.dataset.hash === e.dataset.hash,
  );
}
