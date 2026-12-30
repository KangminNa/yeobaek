// 패널: 맨 위 "지금", 그 아래 "목적", "모은 것", "반박"(검토 보기를 켰을 때), "지난번 작업", "대화".
// 글 내용(낱말, 지운 표현, 목적)은 사용자가 쓴 것이라 늘 textContent로 넣는다(innerHTML 금지).
// 이 모듈은 그리기만 한다. 언제 그릴지는 main.ts가 정한다(입력이 멈췄을 때만).

import type {
  BlockView,
  Card,
  CardKind,
  ClaimView,
  CollectedNote,
  ContextItem,
  DropKind,
  Gate,
  ItemKind,
  Now,
  PointKind,
  PredictView,
  PurposeKind,
  PurposeView,
  Recap,
  ReviewView,
  Turn,
} from "./backend";
import { renderBlockBody } from "./block-render";
import { sync } from "./hold";
import { aiName } from "./ai";

type Child = Node | string | null | false;

export function el(tag: string, attrs: Record<string, string> = {}, ...children: Child[]): HTMLElement {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  for (const c of children) if (c) e.append(c);
  return e;
}

const n = (x: number) => x.toLocaleString("ko-KR");

const GATE_TEXT: Record<Gate, string> = {
  weight: "글을 조금 더 쓰면",
  idle: "쓰기를 잠깐 멈추면",
  cooldown: "방금 찾았으니 조금 뒤에",
  text: "새 글이 조금 더 모이면",
};

/** 자동 수집이 쉬는 까닭을 사람 말로 */
function holdText(why: string): string {
  if (why === "busy") return "자료를 찾는 중입니다. 1분 넘게 걸릴 수 있습니다";
  if (why === "over_budget") return "오늘 자동으로 찾을 양을 다 썼습니다. 대화와 AI에게 쓰기는 계속 됩니다";
  return `멈춤: ${why.replace(/^stopped: /, "")}`;
}

const DROP_TEXT: Record<DropKind, string> = {
  known: "이미 모은 자료",
  echo: "내 글과 같은 말",
  long: "요약이 너무 김",
  numbers: "출처에 없는 숫자",
  quote: "원문에서 구절을 찾지 못함",
  closed: "페이지가 열리지 않음",
  format: "읽을 수 없는 형식(PDF 등)",
  unseen: "찾은 적 없는 주소",
  retracted: "철회된 논문",
  unchecked: "출처를 확인하지 못함",
};

/** 지난 자동 수집의 결과 한 줄. 버린 것이 있으면 몇 개를 왜 뺐는지도 말한다 */
export function collectResult(note: CollectedNote): string {
  if (note.error) return `지난번에는 자료를 찾지 못했습니다. ${note.error.replace(/^자동 수집: /, "")}`;
  const dropped = note.dropped ?? [];
  const total = dropped.reduce((sum, [, k]) => sum + k, 0);
  const added = note.added > 0 ? `자료 ${note.added}개를 더했습니다` : "새로 더할 자료가 없었습니다";
  if (total === 0) return `지난번: ${added}`;
  const why = dropped.map(([kind, k]) => (dropped.length > 1 ? `${DROP_TEXT[kind]} ${k}` : DROP_TEXT[kind])).join(", ");
  return `지난번: ${added}. 찾은 것 가운데 ${total}개는 뺐습니다(${why})`;
}

function row(label: string, ...value: Child[]): HTMLElement[] {
  return [el("dt", {}, label), el("dd", {}, ...value)];
}

function words(ws: string[], empty: string): Child {
  return ws.length ? ws.join(" · ") : el("span", { class: "muted" }, empty);
}

/** 초점 낱말은 많이 나온 차례다. 다 넣으면 검색이 흐려져 앞의 것만 쓴다 */
const SEARCH_WORDS = 3;

/** 이 낱말로 브라우저에서 검색하는 단추. 누를 때만 나간다([`searchClick`]) */
function searchButton(words: string): HTMLElement {
  return el(
    "button",
    { type: "button", class: "link web-search", "data-words": words, title: `브라우저를 열어 구글에서 "${words}"을(를) 검색합니다` },
    "브라우저에서 검색",
  );
}

/** 누른 것이 검색 단추면 그 낱말 */
export function searchClick(target: EventTarget | null): string | null {
  const btn = target instanceof Element ? target.closest<HTMLElement>(".web-search") : null;
  return btn?.dataset.words ?? null;
}

/** `last`는 지난 자동 수집의 결과 한 줄(없으면 빈 글) */
export function renderNow(target: HTMLElement, now: Now, last = "") {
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
        `목적에 적은 낱말 ${total}개 가운데 ${p.covered.length}개를 썼습니다`,
        p.missing.length ? el("div", { class: "muted" }, `아직 쓰지 않음: ${p.missing.slice(0, 6).join(", ")}`) : null,
        p.avoided.length ? el("div", { class: "warn" }, `다루지 않기로 한 낱말: ${p.avoided.join(", ")}`) : null,
      ]
    : [el("span", { class: "muted" }, "목적의 \"하고 싶은 말\"를 채우면 비교합니다")];

  const nx = now.next;
  const waiting = nx.waiting_on.slice(0, 1).map((g) => GATE_TEXT[g]).join();

  target.replaceChildren(
    el(
      "dl",
      {},
      ...row(
        "지금 쓰는 주제",
        words(now.focus, "아직 없음"),
        now.focus.length ? el("div", {}, searchButton(now.focus.slice(0, SEARCH_WORDS).join(" "))) : null,
      ),
      ...row("고민한 곳", hes.length ? el("ul", { class: "plain" }, ...hes) : el("span", { class: "muted" }, "없음")),
      ...row("목적과 비교", ...purpose),
      ...row("오늘 쓴 양", `${n(now.today.typed)}자(본문 전체 ${n(now.today.doc_chars)}자)`),
      ...row(
        "자료 찾기",
        nx.hold
          ? el("div", { class: nx.hold === "busy" ? "muted" : "warn" }, holdText(nx.hold))
          : waiting
            ? el("div", { class: "muted" }, `${waiting} 찾습니다`)
            : el("div", { class: "muted" }, "곧 찾습니다"),
        last && !nx.hold?.startsWith("stopped") && nx.hold !== "busy" ? el("div", { class: "muted" }, last) : null,
      ),
    ),
  );
}

export function renderPurpose(target: HTMLElement, view: PurposeView) {
  const filled = view.fields.filter(([, v]) => v.trim() !== "");
  if (filled.length === 0) {
    target.replaceChildren(
      el("p", { class: "muted" }, "아직 적지 않았습니다. 적어 두면 AI가 여기에 맞춰 자료를 찾고 글을 추천합니다."),
    );
    return;
  }
  // 글 종류 칸이 생기기 전에 쓴 논문의 목적
  const old = view.kind === "paper" && !filled.some(([k]) => k === GENRE) ? "논문 · " : "";
  target.replaceChildren(
    el("dl", {}, ...filled.flatMap(([k, v]) => row(k, v))),
    el("p", { class: "muted small" }, `${old}버전 ${view.version}`),
  );
}

/** 목적의 "글 종류" 칸. 자료 모으기, 대화, 추천이 이 글을 그대로 읽는다(core/purpose.rs의 GENRE와 같은 이름) */
export const GENRE = "글 종류";
/** 고를 수 있는 종류와 칸 모양. 값이 빈 것은 직접 적는다 */
const GENRES: [string, PurposeKind][] = [
  ["논문", "paper"],
  ["블로그", "essay"],
  ["소설", "essay"],
  ["", "essay"],
];

/** 칸마다 무엇을 적을지. 이름은 core/purpose.rs의 칸 이름과 같다 */
const HINTS: Record<string, string> = {
  "하고 싶은 말": "이 글에서 꼭 전하고 싶은 것을 한 문장으로",
  "읽을 사람": "예: 같은 동네에 사는 사람, 심사위원",
  "독자에게 바라는 것": "읽고 나서 무엇을 알거나 하게 되면 좋을까요?",
  "다루지 않을 내용": "예: 나무 이름과 품종 이야기",
  "분량과 마감": "예: A4 두 쪽, 1월 15일까지 학교 신문에",
  "아직 고민 중인 것": "정하지 못한 것을 적어 두면 관련 자료를 찾습니다",
  "연구 질문": "이 논문이 답하려는 물음",
  "기여": "지금까지의 연구에 새로 더하는 것",
  "쓰게 된 계기": "예: 지난여름 가로수가 잘린 일",
  "남기고 싶은 느낌": "예: 담담하지만 아쉬운 느낌",
};

export interface PurposeValue {
  kind: PurposeKind;
  fields: [string, string][];
}

export interface PurposeForm {
  el: HTMLElement;
  /** 지금 적힌 것 */
  value: () => PurposeValue;
}

/** 목적 고치기 양식. 글 종류를 바꿔도 쓴 칸은 지우지 않는다(양식 밖 칸으로 남는다). 저장은 purpose.ts가 한다 */
export function purposeForm(
  view: PurposeView,
  onSave: () => void,
  onCancel: () => void,
): PurposeForm {
  const values = new Map(view.fields);
  let kind = view.kind;
  const fieldsBox = el("div", { class: "fields" });

  const drawFields = () => {
    const names = view.layouts[kind].filter((n) => n !== GENRE);
    for (const k of values.keys()) if (k !== GENRE && !names.includes(k) && values.get(k)!.trim()) names.push(k);
    fieldsBox.replaceChildren(
      ...names.map((name) => {
        const ta = el("textarea", { rows: "2", "data-field": name, placeholder: HINTS[name] ?? "" }) as HTMLTextAreaElement;
        ta.value = values.get(name) ?? "";
        ta.addEventListener("input", () => values.set(name, ta.value));
        return el("label", {}, el("span", {}, name), ta);
      }),
    );
  };

  // 글 종류: 고르면 값과 칸 모양이 함께 정해진다. 목록에 없는 것은 직접 적는다
  let genre = values.get(GENRE)?.trim() ?? "";
  if (!genre && kind === "paper") genre = "논문"; // 이 칸이 생기기 전의 논문
  const listed = GENRES.some(([g]) => g === genre);
  const typed = el("input", { type: "text", "data-field": GENRE, placeholder: "예: 여행기, 보고서" }) as HTMLInputElement;
  typed.value = listed ? "" : genre;
  typed.addEventListener("input", () => values.set(GENRE, typed.value));
  const other = el("label", { class: "genre" }, el("span", {}, GENRE), typed);
  const genres = GENRES.map(([g, k]) => {
    const b = el("button", { type: "button", "data-genre": g }, g || "그 밖의 글");
    b.addEventListener("click", () => pick(g, k));
    return b;
  });
  const pick = (g: string, k: PurposeKind) => {
    kind = k;
    values.set(GENRE, g || typed.value);
    for (const b of genres) {
      b.classList.toggle("on", b.dataset.genre === g);
      b.setAttribute("aria-pressed", String(b.dataset.genre === g));
    }
    other.hidden = g !== "";
    drawFields();
  };

  const save = el("button", { type: "submit" }, "저장");
  const cancel = el("button", { type: "button" }, "취소");
  cancel.addEventListener("click", onCancel);

  const form = el(
    "form",
    { class: "purpose-form" },
    el("div", { class: "kinds", role: "group", "aria-label": GENRE }, ...genres),
    other,
    fieldsBox,
    el("div", { class: "actions" }, save, cancel),
  ) as HTMLFormElement;
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    onSave();
  });
  const now = GENRES.find(([g]) => g === (listed ? genre : ""))!;
  pick(...now);
  return { el: form, value: () => ({ kind, fields: [...values.entries()] }) };
}

const KIND_TEXT: Record<CardKind, string> = {
  evidence: "근거",
  counter: "반론",
  definition: "정의",
  related: "관련",
};

/** 모은 카드. 주소는 단추다(링크로 만들면 앱 창이 그 쪽으로 넘어간다). 누르면 앱이 브라우저로 연다([`sourceClick`]) */
export function renderCards(target: HTMLElement, offBox: HTMLDetailsElement, all: Card[]) {
  const off = all.filter((c) => c.status === "bad");
  offBox.hidden = off.length === 0;
  if (!off.length) offBox.open = false;
  offBox.querySelector("summary")!.textContent = `치운 자료 ${off.length}`;
  syncList(offBox.querySelector("div")!, "cards", off, cardOffEl);
  const cards = all.filter((c) => c.status !== "bad");
  if (cards.length === 0) {
    target.replaceChildren(
      el("p", { class: "muted" }, "글을 쓰다가 잠깐 멈추면 관련 자료를 찾아 여기에 모읍니다. 출처를 확인한 것만 남습니다."),
    );
    return;
  }
  syncList(target, "cards", cards, cardEl);
}

/** 치운 카드 한 줄. 두뇌에는 가지 않는다 */
function cardOffEl(c: Card): HTMLElement {
  return el(
    "li",
    { class: "card-off", "data-id": c.id },
    el("span", { class: "kind" }, KIND_TEXT[c.kind] ?? c.kind),
    " ",
    c.about,
    " ",
    el("button", { type: "button", class: "link card-back", "aria-label": `되돌리기: ${c.about}` }, "되돌리기"),
  );
}

/** 그려 둔 줄이 무엇을 보였는지 */
const signs = new WeakMap<Element, string>();

/** 줄마다 보일 것이 그대로면 그려 둔 줄을 쓴다. 다시 그리면 펼친 것이 접히고 고른 글이 풀린다 */
function syncList<T extends { id: string | number }>(target: HTMLElement, cls: string, items: T[], make: (t: T, old?: HTMLElement) => HTMLElement) {
  let ul = target.querySelector<HTMLElement>(`:scope > ul.${cls}`);
  if (!ul) target.replaceChildren((ul = el("ul", { class: cls })));
  const drawn = new Map([...ul.children].map((c) => [(c as HTMLElement).dataset.id!, c as HTMLElement]));
  sync(
    ul,
    items.map((t) => {
      const old = drawn.get(String(t.id));
      const sign = JSON.stringify(t);
      if (old && signs.get(old) === sign) return old;
      const li = make(t, old);
      signs.set(li, sign);
      return li;
    }),
  );
}

/** 끌어다 놓을 수 있는 카드: 원문 구절이 있어야 한다. 구절에 숫자가 있으면 표·도표도 된다 */
export function droppable(c: Card): { numbers: boolean } | null {
  const quotes = c.sources.map((s) => s.quote ?? "").filter((q) => q.trim());
  return quotes.length ? { numbers: quotes.some((q) => /\d/.test(q)) } : null;
}

/** 웹 주소면 여는 단추와 복사 단추, 본문에 다는 단추. 아니면(서재의 파일, 지난 글) 글자 */
function address(locator: string, index: number): Child[] {
  if (!/^https?:\/\//i.test(locator)) return [locator];
  return [
    el("button", { type: "button", class: "link source-open", "data-index": String(index), title: "브라우저로 엽니다" }, locator),
    " ",
    el("button", { type: "button", class: "link source-copy", title: "주소를 복사합니다" }, "복사"),
    " ",
    el("button", { type: "button", class: "link source-cite", title: "커서가 있는 문장에 [번호]를 달고, 출처 목록에 제목과 주소를 적습니다" }, "출처 달기"),
  ];
}

/** 누른 것이 카드의 출처 단추면 무엇을 할지. 카드가 다시 그려져도 되게 칸에서 위임으로 받는다 */
export function sourceClick(target: EventTarget | null): { card: string; index: number; address: string; act: "open" | "copy" | "cite" } | null {
  const btn = target instanceof Element ? target.closest(".source-open, .source-copy, .source-cite") : null;
  const card = btn?.closest<HTMLElement>(".card");
  const open = btn?.parentElement?.querySelector<HTMLElement>(".source-open");
  if (!btn || !card || !open) return null;
  return { card: card.dataset.id!, index: Number(open.dataset.index), address: open.textContent!, act: btn === open ? "open" : btn.matches(".source-copy") ? "copy" : "cite" };
}

function cardEl(c: Card, old?: HTMLElement): HTMLElement {
  const drop = droppable(c);
  const attrs: Record<string, string> = { class: "card", "data-id": c.id, "data-kind": c.kind };
  if (drop) {
    Object.assign(attrs, {
      draggable: "true",
      "data-card": c.id,
      "data-numbers": String(drop.numbers),
      title: "본문의 문단 사이로 끌어다 놓으면 블록이 됩니다",
    });
  }
  return el(
    "li",
    attrs,
    el("p", {}, el("strong", {}, el("span", { class: "kind" }, `${KIND_TEXT[c.kind] ?? c.kind}: `), c.about), el("span", { class: "fresh", hidden: "" }, "새것")),
    el("p", {}, c.summary),
    el(
      "details",
      { class: "more", ...(old?.querySelector(":scope > .more[open]") ? { open: "" } : {}) },
      el("summary", {}, el("span", { class: "source-name" }, c.sources[0]?.title ?? "출처"), c.sources.length > 1 ? ` 외 ${c.sources.length - 1}` : null),
      ...c.sources.map((s, i) =>
        el(
          "div",
          { class: "source" },
          s.quote ? el("blockquote", {}, s.quote) : null,
          c.sources.length > 1 ? el("p", {}, s.title) : null,
          el("p", { class: "url" }, ...address(s.locator, i)),
        ),
      ),
      el(
        "p",
        { class: "card-actions" },
        drop ? el("button", { type: "button", class: "link card-insert", title: "커서가 있는 문단 뒤에 표·도표·인용 블록으로 넣습니다" }, "블록으로 넣기") : null,
        el("button", { type: "button", class: "link card-dismiss", title: "AI에게 보내지 않고, 다시 모으지도 않습니다", "aria-label": `치우기: ${c.about}` }, "치우기"),
      ),
    ),
  );
}

/** 곧 필요할 자료: 예측한 주제와 미리 찾아 접어 둔 카드. 그 주제를 쓰기 시작하면 카드가 "모은 것"으로 옮겨 간다 */
export function renderPredictions(target: HTMLElement, status: HTMLElement, v: PredictView) {
  const judged = v.hits + v.missed;
  const parts: string[] = [];
  if (judged) parts.push(`짐작이 맞은 횟수 ${v.hits}/${judged}`);
  const last = v.recent[0];
  if (last) parts.push(`최근: ${last.topic} ${last.hit ? "맞음" : "빗나감"}`);
  if (last && !last.hit && last.cards) parts.push(`찾아 둔 자료 ${last.cards}개는 자료 맨 아래로 옮겼습니다`);
  status.textContent = parts.join(" · ");
  if (v.open.length === 0) {
    target.replaceChildren(
      el("p", { class: "muted" }, "다음에 쓸 것 같은 주제의 자료를 미리 찾아 둡니다. 그 주제를 쓰기 시작하면 위의 자료로 올라옵니다."),
    );
    return;
  }
  syncList(target, "predictions", v.open, predictionEl);
}

/** `old`는 같은 예측을 전에 그린 것. 펼쳐 두었으면 펼친 채로 그린다 */
function predictionEl(p: PredictView["open"][number], old?: HTMLElement): HTMLElement {
  return el(
    "li",
    { class: "prediction", "data-id": String(p.id) },
    el("p", {}, el("strong", {}, p.topic)),
    el("p", { class: "muted" }, p.why),
    el("p", { class: "terms" }, ...p.terms.map((t) => el("span", { class: "kind" }, t))),
    el("p", {}, searchButton(p.topic)),
    p.cards.length
      ? el(
          "details",
          old?.querySelector("details[open]") ? { open: "" } : {},
          el("summary", {}, `미리 찾은 자료 ${p.cards.length}`),
          el("ul", { class: "cards" }, ...p.cards.map((c) => cardEl(c))),
        )
      : el("p", { class: "muted" }, "아직 찾은 자료가 없습니다."),
  );
}

const POINT_TEXT: Record<PointKind, string> = {
  counterexample: "반례",
  hidden_premise: "숨은 전제",
  alternative: "다른 설명",
  overgeneralization: "지나친 일반화",
  vague_definition: "모호한 정의",
};

/** 검토 보기: 반박 있는 주장과 견딘 주장, 본문 차례대로. 주장은 사용자가 쓴 문장이라 textContent로만 넣는다 */
export function renderReview(target: HTMLElement, status: HTMLElement, v: ReviewView) {
  const open = v.claims.filter((c) => !c.holds).length;
  const held = v.claims.length - open;
  const parts: string[] = [];
  if (v.claims.length) parts.push(`반론 있음 ${open} · 반론 없음 ${held}`);
  if (v.waiting) parts.push(`검토할 주장 ${v.waiting}개는 입력이 멈추면 봅니다`);
  status.textContent = parts.join(" · ");
  if (v.claims.length === 0) {
    target.replaceChildren(
      el(
        "p",
        { class: "muted" },
        v.waiting
          ? "글의 중심이 되는 주장과 오래 고민한 문장부터 반론을 찾아봅니다."
          : "아직 검토할 주장이 없습니다. 글을 더 쓰면 중심이 되는 주장을 골라 살펴봅니다.",
      ),
    );
    return;
  }
  target.replaceChildren(el("ul", { class: "claims" }, ...v.claims.map(claimEl)));
}

function claimEl(c: ClaimView): HTMLElement {
  return el(
    "li",
    { class: "claim", "data-hash": c.hash, "data-holds": String(c.holds) },
    el("p", { class: "verdict" }, c.holds ? "○ 반론 없음" : "● 반론 있음"),
    el("blockquote", {}, c.sentence),
    c.points.length
      ? el(
          "ul",
          { class: "plain items" },
          ...c.points.map((p) => el("li", {}, el("span", { class: "kind" }, POINT_TEXT[p.kind] ?? p.kind), " ", p.text)),
        )
      : null,
    ...c.conditions.map((k) => el("p", { class: "condition" }, el("span", { class: "kind" }, "이 주장이 맞으려면"), " ", k)),
  );
}

export interface BlockHandlers {
  /** 이 버전으로 돌아간다 */
  version: (v: number) => void;
  caption: (text: string) => void;
  /** 말로 고친다(새 버전). 고른 모델이 있으면 그 모델로 */
  revise: (text: string) => void;
  /** 이 블록에 쓸 모델을 고른다(""이면 역할의 모델) */
  model: (id: string) => void;
  /** 지금 요청을 고른 모델로 한 번 더 만들어 나란히 본다 */
  compare: () => void;
  /** 비교 후보를 치운다(버전은 남는다) */
  dismiss: () => void;
  close: () => void;
}

/** 블록 칸이 고를 수 있는 모델 */
export interface BlockModels {
  /** 고를 수 있는 것(사진이면 그림 모델) */
  choices: { id: string; label: string }[];
  /** 고른 것. ""이면 역할의 모델 */
  chosen: string;
}

const BLOCK_KIND: Record<BlockView["kind"], string> = { chart: "도표", table: "표", quote: "인용", photo: "사진" };

/** 누른 블록: 상태, 버전(누르면 그 버전으로), 출처, 캡션(사용자가 쓴다), 말로 고치기. 글은 모두 textContent */
export function renderBlock(
  target: HTMLElement,
  v: BlockView,
  making: boolean,
  note: string | null,
  h: BlockHandlers,
  models: BlockModels = { choices: [], chosen: "" },
) {
  const closeBtn = el("button", { type: "button", class: "link" }, "닫기");
  closeBtn.addEventListener("click", h.close);
  const status: string[] = [];
  if (making) status.push(v.version ? "고치는 중…" : "만드는 중…");
  else if (note) status.push(`만들지 않았습니다: ${note}`);
  if (!making && v.dropped) status.push(`근거 원문에 없는 숫자가 있는 행 ${v.dropped}개를 뺐습니다`);

  const versions = el(
    "ol",
    { class: "versions" },
    ...v.versions.map((ver) => {
      const b = el(
        "button",
        { type: "button", class: "version", "data-version": String(ver.version), "aria-current": String(ver.version === v.version) },
        `v${ver.version}`,
      ) as HTMLButtonElement;
      b.disabled = making || ver.version === v.version;
      b.addEventListener("click", () => h.version(ver.version));
      return el("li", {}, b, " ", el("span", {}, ver.request), el("span", { class: "muted small" }, ` ${aiName(ver.model)}`));
    }),
  );

  const sources = v.data?.sources.length
    ? el(
        "ol",
        { class: "plain blk-sources" },
        ...v.data.sources.map((s) => el("li", {}, s.title, s.locator !== s.title ? el("span", { class: "url" }, ` ${s.locator}`) : null)),
      )
    : null;

  const cap = el("input", { type: "text", "aria-label": "캡션", placeholder: "캡션은 직접 씁니다" }) as HTMLInputElement;
  cap.value = v.caption;
  const capBtn = el("button", { type: "button" }, "캡션 저장") as HTMLButtonElement;
  capBtn.addEventListener("click", () => h.caption(cap.value));
  cap.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.isComposing && e.keyCode !== 229) h.caption(cap.value);
  });

  const box = el("textarea", {
    rows: "2",
    "aria-label": "블록 고치기",
    placeholder: v.version ? "말로 고칩니다(예: 선으로, 로그 축으로, 2023년 이후만)" : "무엇을 만들지 다시 적어 주세요",
  }) as HTMLTextAreaElement;
  box.disabled = making;
  const send = el("button", { type: "button", class: "primary" }, v.version ? "고치기" : "만들기") as HTMLButtonElement;
  send.disabled = making;
  const go = () => {
    if (box.value.trim()) h.revise(box.value);
  };
  send.addEventListener("click", go);
  box.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      go();
    }
  });

  // 모델: 블록마다 고른다. 비교는 지금 버전의 요청을 고른 모델로 한 번 더 만든다(지금 버전은 그대로)
  const pick = el("select", { class: "blk-model", "aria-label": "이 블록에 쓸 모델" }) as HTMLSelectElement;
  const fallback = v.kind === "photo" ? "설정에서 사진에 고른 모델" : "설정에서 글쓰기에 고른 모델";
  pick.append(el("option", { value: "" }, fallback) as HTMLOptionElement);
  const known = models.choices.some((c) => c.id === models.chosen);
  for (const c of known || !models.chosen ? models.choices : [...models.choices, { id: models.chosen, label: models.chosen }])
    pick.append(el("option", { value: c.id }, c.label) as HTMLOptionElement);
  pick.value = models.chosen;
  pick.disabled = making;
  pick.addEventListener("change", () => h.model(pick.value));
  const cmp = el("button", { type: "button" }, "이 모델로 비교") as HTMLButtonElement;
  cmp.disabled = making || !v.version || !models.chosen;
  cmp.title = !v.version ? "먼저 한 버전을 만들어 주세요" : !models.chosen ? "비교할 모델을 골라 주세요" : "";
  cmp.addEventListener("click", h.compare);

  let compareBox: HTMLElement | null = null;
  const c = v.candidate;
  if (c && !making) {
    const cur = v.versions.find((x) => x.version === v.version);
    const side = (label: string, data: typeof v.data, image: string | null) =>
      el("div", { class: "blk-side" }, el("p", { class: "muted small" }, label), data ? renderBlockBody(data, image) : el("p", { class: "muted" }, "만든 것이 없습니다"));
    const take = el("button", { type: "button", class: "primary" }, `v${c.version} 쓰기`) as HTMLButtonElement;
    take.addEventListener("click", () => h.version(c.version));
    const keep = el("button", { type: "button" }, `v${v.version} 그대로 두기`) as HTMLButtonElement;
    keep.addEventListener("click", h.dismiss);
    compareBox = el(
      "div",
      { class: "blk-compare" },
      el(
        "div",
        { class: "blk-sides" },
        side(`지금 v${v.version} · ${aiName(cur?.model)}`, v.data, v.image),
        side(`비교 v${c.version} · ${aiName(c.model)}`, c.data, c.image),
      ),
      el("div", { class: "write-actions" }, take, keep),
    );
  }

  target.replaceChildren(
    el("p", { class: "blk-panel-head" }, el("strong", {}, `${BLOCK_KIND[v.kind]} ${v.id}`), v.version ? ` · v${v.version}` : "", " ", closeBtn),
    el("p", { class: "blk-panel-status muted small" }, status.join(" · ")),
    compareBox ?? "",
    v.versions.length ? versions : el("p", { class: "muted" }, "아직 만든 버전이 없습니다."),
    sources ?? "",
    el("div", { class: "blk-caption-form" }, cap, capBtn),
    box,
    el("div", { class: "write-actions" }, send),
    el("div", { class: "blk-model-row" }, pick, cmp),
  );
}

const ITEM_TEXT: Record<ItemKind, string> = {
  evidence: "근거",
  counter: "반론",
  structure: "구조",
  gap: "빈틈",
  info: "정보",
  check: "확인",
};

/** 대화. 답은 항목 목록이다(본문 문장은 오지 않는다) */
export function renderTurns(target: HTMLElement, turns: Turn[]) {
  if (turns.length === 0) {
    return target.replaceChildren();
  }
  target.replaceChildren(el("ol", { class: "turns" }, ...turns.map(turnEl)));
}

function turnEl(t: Turn): HTMLElement {
  let answer: Child;
  if (t.pending) answer = el("p", { class: "muted" }, "…");
  else if (t.error) answer = el("p", { class: "warn" }, `답을 받지 못했습니다: ${t.error}`);
  else
    answer = el(
      "ul",
      { class: "plain items" },
      ...t.items.map((i) => el("li", {}, el("span", { class: "kind" }, ITEM_TEXT[i.kind] ?? i.kind), " ", i.text)),
    );
  return el(
    "li",
    { class: "turn" },
    el("p", { class: "question" }, t.question),
    answer,
    t.blocked > 0 ? el("p", { class: "muted small" }, `본문을 대신 쓰는 항목 ${t.blocked}개를 막았습니다`) : null,
  );
}

/** 칸 아래 맥락 칩. 누르면 이번 물음에서 빠지고, 다시 누르면 들어간다. fixed는 누를 수 없다 */
export function renderContext(target: HTMLElement, items: ContextItem[], excluded: Set<string>, toggle: (key: string) => void) {
  target.replaceChildren(
    el("span", { class: "muted" }, "함께 보냄: "),
    ...items.map((c) => {
      const off = excluded.has(c.key);
      const b = el(
        "button",
        {
          type: "button",
          class: `chip${off ? " off" : ""}${c.fixed ? " fixed" : ""}`,
          "data-key": c.key,
          "aria-pressed": String(!off),
          title: c.fixed ? "늘 들어갑니다" : off ? "눌러서 다시 넣기" : "눌러서 이번 물음에서 빼기",
        },
        c.label,
      ) as HTMLButtonElement;
      b.disabled = c.fixed;
      b.addEventListener("click", () => toggle(c.key));
      return b;
    }),
  );
}

const when = (ms: number) =>
  new Date(ms).toLocaleString("ko-KR", { month: "long", day: "numeric", hour: "2-digit", minute: "2-digit" });

/** 지난번 작업. 숫자와 원문만(모델이 쓴 요약이 아니다) */
export function renderPrevious(section: HTMLElement, target: HTMLElement, r: Recap | null) {
  section.hidden = r === null;
  if (!r) {
    target.replaceChildren();
    return;
  }
  target.replaceChildren(
    el(
      "dl",
      {},
      ...row("언제", `${when(r.started_at)} ~ ${when(r.ended_at)}`),
      ...row("한 일", r.summary),
      ...row("쓰던 주제", words(r.focus, "없음")),
      ...row(
        "물어본 것",
        r.open_questions.length
          ? el("ul", { class: "plain" }, ...r.open_questions.map((q) => el("li", {}, q)))
          : el("span", { class: "muted" }, "없음"),
      ),
    ),
  );
}
