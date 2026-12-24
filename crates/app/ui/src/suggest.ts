// 다음에 쓸 것(suggest.rs): 무엇을 쓸지와 근거만 보여준다. 본문에 넣는 버튼은 일부러 없다.
// 근거는 모델의 글이 아니라 앱이 보낸 재료다. 바깥 글이 섞이므로 늘 textContent로 넣는다(innerHTML 금지).

import type { SuggestBasis, SuggestView } from "./backend";
import { el } from "./panel";
import { $, type Desk, jump } from "./desk";
import * as backend from "./backend";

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

/** 패널의 "다음에 쓸 것". 눌렀을 때와, 켜 두었으면 멈췄을 때 추천한다 */
export function createSuggest(d: Desk) {
  /** 멈추면 저절로 추천. 이 컴퓨터에 남긴다. 끄지 않았으면 켜져 있다 */
  const SUGGEST_KEY = "yeobaek.suggest";
  const suggestAuto = $("suggest-auto") as HTMLInputElement;
  suggestAuto.checked = localStorage.getItem(SUGGEST_KEY) !== "0";
  let busy = false;

  async function sendSuggesting() {
    try {
      await backend.setSuggesting(suggestAuto.checked);
    } catch (e) {
      d.notice(`저절로 추천을 바꾸지 못했습니다: ${e}`);
    }
  }
  suggestAuto.addEventListener("change", () => {
    localStorage.setItem(SUGGEST_KEY, suggestAuto.checked ? "1" : "0");
    void sendSuggesting();
  });
  void sendSuggesting(); // 앱은 화면이 알려 줄 때까지 저절로 추천하지 않는다

  function show(v: backend.SuggestView) {
    const go = $("suggest-go") as HTMLButtonElement;
    renderSuggest($("suggest"), $("suggest-status"), go, v, {
      jump: (range) => jump(d, range),
      dismiss: (event, index) => {
        const seq = d.seq();
        backend
          .dismissSuggestion(event, index)
          .then((next) => seq === d.seq() && show(next))
          .catch((e) => d.notice(`치우지 못했습니다: ${e}`));
      },
    });
    if (busy) {
      go.disabled = true;
      go.textContent = "고르는 중…";
    }
  }

  async function refresh() {
    if (!d.opened()) return;
    const seq = d.seq();
    try {
      const v = await backend.suggestView();
      if (seq === d.seq() && v) show(v);
    } catch {
      // 다음 멈춤에 다시 그린다
    }
  }

  $("suggest-go").addEventListener("click", async () => {
    if (!d.opened() || busy) return;
    const seq = d.seq();
    busy = true;
    const go = $("suggest-go") as HTMLButtonElement;
    go.disabled = true;
    go.textContent = "고르는 중…";
    $("suggest-status").textContent = "목적, 본문, 모은 자료, 서재에서 찾은 조각을 대화 모델에 보냅니다.";
    try {
      await d.flush();
      const v = await backend.suggestNow();
      busy = false;
      if (seq === d.seq()) show(v);
    } catch (e) {
      busy = false;
      if (seq === d.seq()) d.notice(`추천받지 못했습니다: ${e}`);
    }
    if (seq !== d.seq()) await refresh();
    else if ($("suggest-go").textContent === "고르는 중…") await refresh();
  });

  return { refresh };
}
