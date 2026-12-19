// 패널: 맨 위 "지금", 그 아래 "목적", "모은 것".
// 글 내용(낱말, 지운 표현, 목적)은 사용자가 쓴 것이라 늘 textContent로 넣는다(innerHTML 금지).
// 이 모듈은 그리기만 한다. 언제 그릴지는 main.ts가 정한다(입력이 멈췄을 때만).

import type { Card, CardKind, Gate, Now, PurposeKind, PurposeView } from "./backend";

type Child = Node | string | null | false;

export function el(tag: string, attrs: Record<string, string> = {}, ...children: Child[]): HTMLElement {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  for (const c of children) if (c) e.append(c);
  return e;
}

const n = (x: number) => x.toLocaleString("ko-KR");

const GATE_TEXT: Record<Gate, string> = {
  weight: "신호가 더 쌓이길",
  idle: "입력이 멈추길",
  cooldown: "직전 수집 뒤 쉬는 중",
};

function row(label: string, ...value: Child[]): HTMLElement[] {
  return [el("dt", {}, label), el("dd", {}, ...value)];
}

function words(ws: string[], empty: string): Child {
  return ws.length ? ws.join(" · ") : el("span", { class: "muted" }, empty);
}

export function renderNow(target: HTMLElement, now: Now) {
  const hes = now.hesitations.slice(0, 3).map((h) =>
    el(
      "li",
      {},
      el("s", {}, h.deleted),
      h.sentence ? el("span", { class: "muted" }, ` → ${h.sentence}`) : null,
    ),
  );

  const p = now.purpose;
  const total = p.covered.length + p.missing.length;
  const purpose: Child[] = p.has_topic
    ? [
        `목적 낱말 ${p.covered.length}/${total} 나옴`,
        p.missing.length ? el("div", { class: "muted" }, `아직: ${p.missing.slice(0, 6).join(", ")}`) : null,
        p.avoided.length ? el("div", { class: "warn" }, `다루지 않기로 한 낱말: ${p.avoided.join(", ")}`) : null,
      ]
    : [el("span", { class: "muted" }, "목적의 \"한 문장으로\"를 채우면 비교합니다")];

  const nx = now.next;
  const waiting = nx.waiting_on.map((g) => GATE_TEXT[g]).join(", ");

  target.replaceChildren(
    el(
      "dl",
      {},
      ...row("초점", words(now.focus, "아직 없음")),
      ...row("망설인 곳", hes.length ? el("ul", { class: "plain" }, ...hes) : el("span", { class: "muted" }, "없음")),
      ...row("목적과의 거리", ...purpose),
      ...row("오늘", `${n(now.today.typed)}자 씀 · 본문 ${n(now.today.doc_chars)}자`),
      ...row(
        "다음 수집",
        `무게 ${nx.weight.toFixed(1)} / ${nx.threshold}`,
        waiting ? el("div", { class: "muted" }, `기다리는 것: ${waiting}`) : null,
      ),
    ),
  );
}

export function renderPurpose(target: HTMLElement, view: PurposeView) {
  const filled = view.fields.filter(([, v]) => v.trim() !== "");
  if (filled.length === 0) {
    target.replaceChildren(el("p", { class: "muted" }, "비어 있습니다. 비워둬도 쓸 수 있습니다."));
    return;
  }
  target.replaceChildren(
    el("dl", {}, ...filled.flatMap(([k, v]) => row(k, v))),
    el("p", { class: "muted small" }, `${view.kind === "paper" ? "논문" : "글"} · 버전 ${view.version}`),
  );
}

/**
 * 목적 고치기 양식. 논문 ↔ 글을 바꿔도 쓴 칸은 지우지 않는다(양식 밖 칸으로 남는다).
 * 저장하면 onSave(kind, fields), 취소하면 onCancel.
 */
export function purposeForm(
  view: PurposeView,
  onSave: (kind: PurposeKind, fields: [string, string][]) => void,
  onCancel: () => void,
): HTMLElement {
  const values = new Map(view.fields);
  let kind = view.kind;
  const fieldsBox = el("div", { class: "fields" });

  const drawFields = () => {
    const names = [...view.layouts[kind]];
    for (const k of values.keys()) if (!names.includes(k) && values.get(k)!.trim()) names.push(k);
    fieldsBox.replaceChildren(
      ...names.map((name) => {
        const ta = el("textarea", { rows: "2", "data-field": name }) as HTMLTextAreaElement;
        ta.value = values.get(name) ?? "";
        ta.addEventListener("input", () => values.set(name, ta.value));
        return el("label", {}, el("span", {}, name), ta);
      }),
    );
  };

  const kindButton = (k: PurposeKind, label: string) => {
    const b = el("button", { type: "button", "data-kind": k }, label);
    b.addEventListener("click", () => {
      kind = k;
      for (const x of form.querySelectorAll("[data-kind]")) x.classList.toggle("on", x === b);
      drawFields();
    });
    if (k === kind) b.classList.add("on");
    return b;
  };

  const save = el("button", { type: "submit" }, "저장");
  const cancel = el("button", { type: "button" }, "취소");
  cancel.addEventListener("click", onCancel);

  const form = el(
    "form",
    { class: "purpose-form" },
    el("div", { class: "kinds" }, kindButton("paper", "논문"), kindButton("essay", "글")),
    fieldsBox,
    el("div", { class: "actions" }, save, cancel),
  ) as HTMLFormElement;
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    onSave(kind, [...values.entries()]);
  });
  drawFields();
  return form;
}

const KIND_TEXT: Record<CardKind, string> = {
  evidence: "근거",
  counter: "반론",
  definition: "정의",
  related: "관련",
};

/** 모은 카드. 주소는 글자로만 보인다(누르면 앱 창이 그 쪽으로 넘어가므로 링크를 만들지 않는다) */
export function renderCards(target: HTMLElement, cards: Card[]) {
  if (cards.length === 0) {
    target.replaceChildren(
      el("p", { class: "muted" }, "신호가 쌓이고 입력이 멈추면 자료를 찾아 여기에 쌓습니다. 출처를 확인한 것만 남깁니다."),
    );
    return;
  }
  target.replaceChildren(
    el(
      "ul",
      { class: "cards" },
      ...cards.map((c) =>
        el(
          "li",
          { class: "card", "data-kind": c.kind },
          el("p", {}, el("span", { class: "kind" }, KIND_TEXT[c.kind] ?? c.kind), " ", el("strong", {}, c.about)),
          el("p", {}, c.summary),
          ...c.sources.map((s) =>
            el(
              "div",
              { class: "source" },
              s.quote ? el("blockquote", {}, s.quote) : null,
              el("p", { class: "muted" }, s.title),
              el("p", { class: "url" }, s.locator),
            ),
          ),
        ),
      ),
    ),
  );
}
