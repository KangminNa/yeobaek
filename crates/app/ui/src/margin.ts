// 여백: 글 옆의 한 단(#side). 쓰는 동안은 비어 있고, 멈추거나 마우스를 움직이면 이어 쓸 문단과 같은 높이에서 시작한다.
// 비울 때는 숨기기만 한다. 그려 둔 것과 굴린 자리는 그대로다. "쓰는 동안에도 보기"를 켜면 비우지 않는다.

import { $, type Desk } from "./desk";

const KEY = "yeobaek.writing";
/** 맨 위에 두는 틈(style.css의 제목 자리와 같다) */
const TOP = 40;

/** `anchor`는 보이는 첫 추천과 그것이 이어질 문단의 자리. 없으면 커서가 있는 문단 */
export function createMargin(d: Desk, anchor: () => { key: string; at: number | null } | null) {
  const side = $("side");
  const show = $("show-writing");
  let always = localStorage.getItem(KEY) === "1";
  let quiet = false;

  function set(on: boolean) {
    if (on === quiet) return;
    quiet = on;
    document.body.classList.toggle("quiet", on);
    if (!on) place();
  }

  /** 지난번에 맞춘 추천 */
  let placed = "";
  /** 읽거나 만지는 중에는 옮기지 않는다. 다만 새로 온 추천은 처음부터 제 높이에 둔다 */
  const held = (key: string) =>
    side.scrollTop > 0 || $("ask").contains(document.activeElement) || (key === placed && (side.matches(":hover") || side.contains(document.activeElement)));

  function place() {
    const first = anchor();
    const key = first ? `${d.seq()} ${first.key}` : "";
    if (quiet || side.hidden || held(key)) return;
    placed = key;
    let top = TOP;
    if (d.opened()) {
      const { view } = d;
      const at = Math.min(first?.at ?? view.state.selection.main.head, view.state.doc.length);
      const line = getComputedStyle(side).lineHeight;
      const y = view.documentTop + view.lineBlockAt(at).top - side.getBoundingClientRect().top;
      // 추천과 물음 칸이 창 안에 들어오게 올린다
      const need = $("suggest-panel").hidden ? side.clientHeight / 2 : $("suggest-panel").offsetHeight + TOP;
      top = Math.max(TOP, Math.min(y + (view.defaultLineHeight - parseFloat(line)) / 2, side.clientHeight - need));
    }
    side.style.paddingTop = `${Math.round(top)}px`;
  }

  let asked = 0;
  /** 다음 그림에서 한 번만 */
  const later = () => {
    cancelAnimationFrame(asked);
    asked = requestAnimationFrame(place);
  };
  d.view.scrollDOM.addEventListener("scroll", later, { passive: true });
  window.addEventListener("resize", later);
  // 글자가 밀려 저절로 생긴 움직임은 움직인 것이 아니다
  window.addEventListener("pointermove", (e) => (e.movementX || e.movementY) && set(false), { capture: true, passive: true });

  window.addEventListener("pointerdown", () => set(false), { capture: true, passive: true });

  const draw = () => show.setAttribute("aria-pressed", String(always));
  show.addEventListener("click", () => {
    always = !always;
    localStorage.setItem(KEY, always ? "1" : "0");
    draw();
  });
  draw();

  return {
    /** 본문을 쳤다 */
    typed: () => set(!always),
    /** 멈췄거나 여백으로 간다 */
    wake: () => set(false),
    place: later,
  };
}
