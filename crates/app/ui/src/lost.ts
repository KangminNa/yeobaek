import type { LostView } from "./backend";
import { el } from "./panel";

/** 저장하지 못하고 꺼진 글이 있다고 알리는 줄(본문 위). 고르기 전에는 아무것도 바꾸지 않는다 */
export function createLost(root: HTMLElement, d: { restore: () => Promise<void>; drop: (file: string | null) => Promise<void> }) {
  const close = () => {
    root.hidden = true;
    root.replaceChildren();
  };

  function show(v: LostView | null | undefined) {
    close();
    if (!v) return;
    const when = new Date(v.at_ms).toLocaleString("ko-KR", { month: "long", day: "numeric", hour: "numeric", minute: "2-digit" });
    const chars = [...v.lost].length;
    const part = (title: string, text: string) => [el("p", { class: "muted small" }, title), el("div", { class: "lost-text" }, text || "(없음)")];
    const restore = el("button", { type: "button" }, "되살리기") as HTMLButtonElement;
    const drop = el("button", { type: "button", class: "link" }, "그대로 두기") as HTMLButtonElement;
    const once = (f: () => Promise<void>) => async () => {
      restore.disabled = drop.disabled = true;
      try {
        await f();
      } finally {
        restore.disabled = drop.disabled = false;
      }
    };
    restore.addEventListener("click", once(d.restore));
    drop.addEventListener("click", once(() => d.drop(v.file)));
    root.replaceChildren(
      el("p", {}, el("strong", {}, "저장되지 않은 글이 있습니다."), ` ${when}까지 쓴 것입니다${chars ? `(${chars.toLocaleString("ko-KR")}자)` : ""}.`),
      el("details", {}, el("summary", {}, "다른 곳 보기"), ...part("그때 글", v.lost), ...part("지금 글의 그 자리", v.here)),
      el("p", { class: "lost-go" }, restore, drop, el("span", { class: "muted small" }, "되살리면 본문 전체가 그때 글로 바뀌고, 지금 글은 .yeobaek/판에 남습니다.")),
    );
    root.hidden = false;
  }

  return { show, close };
}
