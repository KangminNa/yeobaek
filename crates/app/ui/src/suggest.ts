// 다음에 쓸 것(suggest.rs): 무엇을 쓸지와 근거만 보여준다. 본문에 넣는 버튼은 일부러 없다.
// 근거는 모델의 글이 아니라 앱이 보낸 재료다. 바깥 글이 섞이므로 늘 textContent로 넣는다(innerHTML 금지).

import type { SuggestBasis, SuggestView } from "./backend";
import { el } from "./panel";

const KIND: Record<SuggestBasis["kind"], string> = {
  purpose: "목적",
  missing: "목적에만 있는 낱말",
  paragraph: "내 문단",
  here: "지금 문단",
  card: "모은 자료",
  library: "서재",
  pin: "결정",
};

export interface SuggestHandlers {
  jump: (range: [number, number]) => void;
  dismiss: (event: number, index: number) => void;
}

const time = (ms: number) => new Date(ms).toLocaleString("ko-KR", { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });

function basis(b: SuggestBasis, h: SuggestHandlers): HTMLElement {
  const body = [el("span", { class: "kind" }, KIND[b.kind]), " ", b.title ? `${b.title}: ` : "", b.text];
  const range = b.range;
  if (!range) return el("li", {}, ...body);
  const go = el("button", { type: "button", class: "read-claim", title: "본문의 이 문단으로 갑니다" }, ...body);
  go.addEventListener("click", () => h.jump(range));
  return el("li", {}, go);
}

export function renderSuggest(target: HTMLElement, status: HTMLElement, go: HTMLButtonElement, v: SuggestView, h: SuggestHandlers) {
  go.disabled = v.short !== null;
  go.textContent = v.done ? "다시 추천받기" : "추천받기";
  status.textContent = v.done ? `${v.done.model} · ${time(v.done.at)}` : "";
  if (!v.items.length) {
    target.replaceChildren(
      el("p", { class: "muted" }, v.short ?? (v.done ? "남은 추천이 없습니다." : "목적, 쓴 글, 모은 자료를 보고 다음에 무엇을 쓰면 좋을지 짚어 줍니다. 문장은 쓰지 않습니다.")),
    );
    return;
  }
  target.replaceChildren(
    el(
      "ul",
      { class: "suggestions" },
      ...v.items.map((s) => {
        const off = el("button", { type: "button", class: "link", "aria-label": `치우기: ${s.what}`, title: "다시 추천하지 않습니다" }, "치우기");
        off.addEventListener("click", () => h.dismiss(s.event, s.index));
        return el(
          "li",
          { class: "suggestion" },
          el("p", { class: "suggest-what" }, el("strong", {}, s.what), " ", off),
          el("p", {}, s.why),
          el("ul", { class: "suggest-basis" }, ...s.basis.map((b) => basis(b, h))),
        );
      }),
    ),
  );
}
