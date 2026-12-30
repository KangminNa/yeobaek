// AI 추천 칸(suggest.rs): AI가 다음에 이어질 글을 여기에 쓴다. 본문은 "본문에 넣기"를 눌러야 바뀐다.
//
// - 추천 글은 써줘의 미리보기와 같다(점선은 아직 본문이 아니라는 뜻). 같은 요청 번호로 넣고, 앱이 같은 글인지 확인해 AI가 쓴 글로 남긴다.
// - 넣을 자리는 AI가 이어 쓴 문단 바로 뒤다. 그 문단의 끝을 글 앞에 보인다. 커서가 있는 문단 뒤에 넣을 수도 있다(place.ts).
// - 넣었는지는 화면이 기억하지 않는다. 앱이 본문의 작성 출처에서 찾는다. 되돌리면 다시 넣을 수 있다.
// - 새 추천이 와도 읽던 것을 바꿔 끼우지 않고 "새 추천 보기"를 보인다. 저절로 바꾸는 때는 둘뿐이다: 보던 것을 모두 넣거나 치운 뒤에 새것이 왔을 때,
//   새것이 온 뒤에 글을 더 쓰고 멈췄을 때(keeps). 보이는 것이 그대로인 추천은 다시 그리지 않는다(적던 말과 초점이 남는다).
// - 자리는 누를 때마다 앱에서 다시 받는다. 그사이 쓴 글만큼 밀렸을 수 있다.
// - 근거는 모델의 글이 아니라 앱이 보낸 재료다. 바깥 글이 섞이므로 늘 textContent로 넣는다(innerHTML 금지).

import { isolateHistory } from "@codemirror/commands";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

import type { SuggestBasis, SuggestItem, SuggestVersion, SuggestView } from "./backend";
import * as backend from "./backend";
import { $, type Desk, MOD, cursor, jump } from "./desk";
import { hold, reading, sync } from "./hold";
import { aiMake } from "./input";
import { el } from "./panel";
import { TODO, placeText, splitSources } from "./place";
import { aiName } from "./ai";

const KIND: Record<SuggestBasis["kind"], string> = {
  purpose: "목적",
  missing: "목적에 적고 아직 안 쓴 낱말",
  paragraph: "내 문단",
  here: "지금 문단",
  card: "모은 자료",
  library: "서재",
  pin: "결정",
};
const ABOUT = "누르면 AI가 지금까지 쓴 글과 자료를 보고 다음 문단을 써 봅니다. 마음에 들면 \u201c본문에 넣기\u201d를 누르세요.";
const AUTO = "쓰다가 멈출 때도 자동으로 추천합니다. 이때 가져온 지난 대화는 보내지 않습니다.";
const SENT = "목적, 본문, 모은 자료, 서재에서 찾은 조각(가져온 지난 대화도)을 AI에 보냈습니다. 계속 쓰셔도 됩니다.";
const RUNNING = "쓰다가 멈춘 사이 AI가 추천 글을 쓰고 있습니다.";
const KEPT = "새 추천이 왔습니다. 보던 것은 그대로 두었습니다.";

/** 추천 하나를 어떻게 보고 있나. 글을 열면 비운다 */
interface Ui {
  /** 사용자가 펴거나 접었다. 본문에 넣은 뒤에는 따로 센다(넣으면 접히고, 되돌리면 전처럼 보인다) */
  open?: boolean;
  openPlaced?: boolean;
  /** "추천 이유와 고치기"을 폈다 */
  more?: boolean;
  /** 보고 있는 글(versions의 차례). 없으면 마지막 것 */
  at?: number;
  /** 다시 쓰는 중 */
  making?: boolean;
  /** 다시 쓰지 못한 까닭 */
  failed?: string;
  /** 고쳐 달라고 적던 말 */
  ask?: string;
  /** 치운 때. 글을 더 쓰면 비운다: 그때까지 그 자리에 되돌리기가 보인다 */
  off?: number;
}

const keyOf = (s: SuggestItem) => `${s.event}:${s.index}`;
const time = (ms: number) => new Date(ms).toLocaleString("ko-KR", { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });

/** 채우거나 확인할 곳(대괄호)을 굵게 */
function marked(text: string): (HTMLElement | string)[] {
  const out: (HTMLElement | string)[] = [];
  let end = 0;
  for (const m of text.matchAll(new RegExp(TODO, "g"))) {
    out.push(text.slice(end, m.index), el("b", {}, m[0]));
    end = m.index + m[0].length;
  }
  return [...out, text.slice(end)];
}

/** `reveal`은 정보 칸의 그 카드를 보인다. 없으면 거짓 */
export function createSuggest(d: Desk, reveal: (card: string) => boolean) {
  /** 멈추면 저절로 추천. 이 컴퓨터에 남긴다. 켜지 않았으면 꺼져 있다(글은 쓰는 사람이 이끈다) */
  const AUTO_KEY = "yeobaek.suggest";
  const auto = $("suggest-auto") as HTMLInputElement;
  auto.checked = localStorage.getItem(AUTO_KEY) === "1";
  const panel = $("suggest-panel");
  const go = $("suggest-go");
  const more = $("suggest-new");

  let view: SuggestView | null = null;
  /** 보고 있는 묶음 */
  const shown = () => view?.done?.event ?? null;
  let ui = new Map<string, Ui>();
  /** 그려 둔 추천과 그때 보인 것 */
  let drawn = new Map<string, { sign: string; li: HTMLElement }>();
  /** 누른 추천을 기다리는 글(desk의 seq). 없으면 -1 */
  let asked = -1;
  const busy = () => asked === d.seq();
  let failed = "";
  let inserting = false;
  /** 이 칸에서 마우스를 마지막으로 움직인 때. 나가면 0 */
  let touched = 0;

  for (const e of ["pointermove", "pointerdown", "wheel"]) panel.addEventListener(e, () => (touched = Date.now()), { passive: true });
  panel.addEventListener("pointerleave", () => (touched = 0));
  /** 고쳐 달라고 한 글이 그려진 때. 본 뒤에 더 써야 바꾼다 */
  let answered = 0;
  /** 고칠 말을 적는 중. 그 추천을 옮기거나 갈면 초점과 조합이 끊긴다 */
  const asking = () => !!document.activeElement?.matches(".suggest-ask");

  const stateOf = (key: string) => {
    if (!ui.has(key)) ui.set(key, {});
    return ui.get(key)!;
  };
  const find = (v: SuggestView | null, key: string) => v && [...v.items, ...v.past].find((s) => keyOf(s) === key);
  /** 보이는 것: 치운 것은 방금 치웠을 때만 */
  const seen = (s: SuggestItem) => !s.off || !!stateOf(keyOf(s)).off;
  /** 볼 수 있는 글의 차례: 글이 있는 것만. 하나도 없으면 마지막 것 */
  const readable = (s: SuggestItem) => {
    const all = s.versions.map((_, i) => i).filter((i) => s.versions[i].text);
    return all.length ? all : [s.versions.length - 1];
  };
  /** 지금 보고 있는 글의 차례 */
  const current = (s: SuggestItem) => {
    const all = readable(s);
    const at = stateOf(keyOf(s)).at;
    return at !== undefined && all.includes(at) ? at : all[all.length - 1];
  };
  /** 글을 막 열었으면 커서는 맨 앞에 있을 뿐이다. 그때는 앱이 머무는 곳을 고른다 */
  const here = () => (d.moved() ? cursor(d) : null);

  /** 앱이 지금 본문을 아는 채로 추천을 읽는다. 그래야 자리가 지금 본문의 자리다. 본문이 계속 바뀌면 null */
  async function fresh(): Promise<SuggestView | null> {
    const seq = d.seq();
    for (let i = 0; i < 20 && seq === d.seq(); i++) {
      const doc = d.view.state.doc;
      if (await d.synced()) {
        const v = await backend.suggestView(shown());
        if (seq === d.seq() && d.view.state.doc === doc) return v;
      }
      await new Promise((r) => setTimeout(r, 50));
    }
    return null;
  }

  /** 고칠 말을 적거나 고친 글을 기다리는 중 */
  const busyWith = (v: SuggestView) => asking() || v.items.some((s) => stateOf(keyOf(s)).making);

  /** 새 추천이 와 있어도 보던 것을 그대로 둘까. 본문을 떠나 있으면 typedAt은 0이다 */
  function keeps(v: SuggestView): boolean {
    if (busyWith(v)) return true;
    return v.items.some((s) => !s.placed && !s.off) && (d.typedAt() <= Math.max(v.newer!, answered) || touched > d.typedAt());
  }

  /** 지금 글 기준으로 다시 받는다(AI를 부르지 않는다). 새 추천이 와 있으면 규칙대로 바꾸거나(auto), 그대로 두거나(stay), 그것을 본다(new).
   * 그리기만 하므로 조합 중인 글자는 기다리지 않는다(맥은 마지막 음절을 다음 글쇠까지 조합 중으로 둔다) */
  async function refresh(how: "auto" | "stay" | "new" = "auto") {
    if (!d.opened()) return;
    const [seq, from] = [d.seq(), shown()];
    try {
      await d.flush();
      const v = await backend.suggestView(how === "new" ? null : from);
      if (seq !== d.seq()) return;
      d.paint("suggest", () => {
        if (from !== shown()) return void refresh(how); // 기다리는 사이 다른 묶음을 그렸다
        if (how === "auto" && v.newer !== null && !keeps(v)) return void refresh("new");
        show(v);
      });
    } catch {
      // 다음 멈춤에 다시 그린다
    }
  }

  function show(v: SuggestView) {
    if (v.done?.event !== shown() || v.newer !== view?.newer) failed = ""; // 그 뒤에 새 추천이 왔다
    for (const u of ui.values()) if (u.off && d.typedAt() > u.off) u.off = undefined;
    view = v;
    draw();
  }

  function statusText(v: SuggestView): string {
    if (busy()) return SENT;
    if (v.running) return RUNNING;
    if (failed) return `추천받지 못했습니다: ${failed.replace(/\.$/, "")}.${v.done ? " 아래는 지난번 추천입니다." : ""}`;
    if (v.short) return v.short;
    if (!v.done) return auto.checked ? `${ABOUT} ${AUTO}` : ABOUT;
    if (v.newer !== null) return KEPT;
    return v.items.some(seen) ? `AI(${aiName(`${v.done.brain}/${v.done.model}`)})가 썼습니다 · ${time(v.done.at)}` : "남은 추천이 없습니다.";
  }

  /** 위의 추천이 바뀌어도 읽던 것(추천이나 대화)은 제자리에 둔다 */
  function draw() {
    const box = $("side");
    const edge = box.getBoundingClientRect().top;
    // 맨 위에 있으면 새 추천을 보인다. 다만 물음 칸에 있으면 읽던 답이 먼저다
    const keep = box.scrollTop > 0 || $("ask").contains(document.activeElement);
    const at = keep ? [...box.querySelectorAll(".suggestion, .turn")].find((e) => e.getBoundingClientRect().bottom > edge) : undefined;
    const key = (at as HTMLElement | undefined)?.dataset.key;
    const list = at?.parentElement;
    const below = keep && !at ? reading(box) : undefined; // 아래의 자료를 읽는 중이다
    if (below) return hold(box, below, drawAll, () => null);
    hold(box, at, drawAll, () => {
      // 지난 추천으로 간 것은 따라가지 않는다(새로 받은 것이 칸 밖에 남는다)
      const now = key ? box.querySelector(`[data-key="${key}"]`) : null;
      return now?.parentElement === list ? now : null;
    });
  }

  function drawAll() {
    const v = view;
    if (!v) return;
    const inside = panel.contains(document.activeElement);
    go.textContent = busy() ? "쓰는 중…" : v.done ? "다시 추천받기" : "추천받기";
    go.setAttribute("aria-disabled", String(busy() || v.short !== null));
    more.hidden = v.newer === null || busy();
    $("suggest-status").textContent = statusText(v);
    $("suggest-rest").textContent = auto.checked && v.resting ? v.resting : "";
    sync($("suggest"), v.items.filter(seen).map((s, i) => itemOf(s, i === 0)));
    const past = $("suggest-past");
    const old = v.past.filter(seen);
    past.hidden = !old.length;
    sync(past.querySelector("ul")!, old.map((s) => itemOf(s, false)));
    // 초점이 있던 것이 없어졌다. 다음 글쇠가 갈 곳을 이 칸에 남긴다
    if (inside && !panel.contains(document.activeElement)) (panel.querySelector<HTMLElement>("#suggest summary") ?? go).focus();
  }

  /** 추천 하나. 보이는 것이 그대로면 그려 둔 것을 쓴다. `open`은 사용자가 여닫지 않았을 때 펼칠지(넣은 것은 접는다) */
  function itemOf(s: SuggestItem, open: boolean): HTMLElement {
    const key = keyOf(s);
    const u = stateOf(key);
    const n = current(s);
    const v = s.versions[n];
    const basis = v.basis.map((b) => [b.kind, b.title, b.text, !!b.range, b.card]);
    const sign = JSON.stringify([v.what, v.why, v.text, !!v.tail, basis, s.placed, s.off, n, readable(s), u.making, u.failed]);
    const old = drawn.get(key);
    const on = document.activeElement;
    // 고칠 말을 적는 중이면 다음에 간다. 지금 갈면 조합하던 글자가 끊긴다
    const writing = on instanceof HTMLTextAreaElement && !on.readOnly && !!old?.li.contains(on) && !u.making;
    const same = !!old && (old.sign === sign || writing);
    const li = same ? old.li : build(key, s, v);
    const box = li.querySelector("details");
    const want = s.placed ? !!u.openPlaced : (u.open ?? open);
    if (box && box.open !== want) box.open = want;
    if (same) {
      // 이어 쓰면 앞 문단의 끝만 달라진다. 그 줄만 바꾼다: 통째로 갈면 초점과 골라 둔 글이 풀린다
      const tail = li.querySelector("button.suggest-tail")?.lastChild;
      if (v.tail && tail && tail.textContent !== v.tail) tail.textContent = v.tail;
      return li;
    }
    const act = on instanceof HTMLElement && old?.li.contains(on) ? on.dataset.act : undefined;
    old?.li.replaceWith(li);
    drawn.set(key, { sign, li });
    if (act) (li.querySelector<HTMLElement>(`[data-act="${act}"]`) ?? li.querySelector<HTMLElement>("summary, button"))?.focus({ preventScroll: true });
    return li;
  }

  function build(key: string, s: SuggestItem, v: SuggestVersion): HTMLElement {
    const u = stateOf(key);
    const id = `suggest-${key.replace(":", "-")}`;
    /** `act`는 다시 그린 뒤 초점을 돌려줄 자리의 이름. 못 누르는 동안에도 초점은 남긴다 */
    const button = (act: string, text: string, on: () => void, more: Record<string, string> = {}, off = false) => {
      const b = el("button", { type: "button", "data-act": act, "aria-disabled": String(off), ...more }, text);
      b.addEventListener("click", () => off || on());
      return b;
    };

    if (s.off) {
      const back = button("back", "되돌리기", () => void dismiss(key, false), { class: "link", "aria-label": `되돌리기: ${v.what}` });
      return el("li", { class: "suggestion", "data-key": key }, el("p", { class: "suggest-note" }, `치웠습니다: ${v.what} `, back));
    }
    const head = el("summary", { "data-act": "title" }, el("strong", { class: "suggest-what" }, v.what), s.placed ? el("span", { class: "suggest-placed" }, "본문에 넣음") : null);
    head.addEventListener("click", () => (u[s.placed ? "openPlaced" : "open"] = !(head.parentElement as HTMLDetailsElement).open));
    const why = el("p", { class: "suggest-why" }, v.why);
    const body: (HTMLElement | null)[] = [];
    const more: (HTMLElement | null)[] = [];

    if (v.text && !s.placed) {
      const where = v.tail
        ? button("tail", "", () => void visit(key, (w) => w.after), { class: "suggest-tail", title: "이 문단 바로 뒤에 넣습니다. 누르면 그 문단으로 갑니다" })
        : el("p", { class: "suggest-tail" }, "커서가 있는 문단 뒤에 넣습니다(커서를 둔 적이 없으면 글 끝에)");
      if (v.tail) where.append("넣을 자리: ", v.tail);
      const [own, sources] = splitSources(v.text);
      body.push(
        el(
          "div",
          { class: "suggest-text" },
          el("p", { id }, ...marked(own)),
          sources ? el("p", { class: "suggest-sources" }, sources) : null,
        ),
      );
      // 이어질 문단이 있으면 여백이 그 높이에서 시작한다. 없으면 어디에 들어가는지 늘 보인다
      const here = button("here", "커서가 있는 문단 뒤에 넣기", () => void insert(key, true), { class: "link" });
      if (v.tail) more.push(where, here);
      else body.push(where);
    }
    const note = u.making ? "다시 쓰는 중… 계속 쓰셔도 됩니다." : u.failed ? `다시 쓰지 못했습니다: ${u.failed}` : "";
    if (!s.placed) body.push(note ? el("p", { class: "suggest-note" }, note) : null, turnsOf(key, s), actionsOf(key, v, id, button));
    if (v.text) more.unshift(why, basisOf(key, v), s.placed ? null : askOf(key, v));
    else body.push(why, basisOf(key, v));
    if (more.length) {
      const fold = el("details", { class: "more" }, el("summary", { "data-act": "more" }, s.placed ? "추천 이유" : "추천 이유와 고치기"), ...more) as HTMLDetailsElement;
      fold.open = !!u.more;
      fold.addEventListener("toggle", () => (u.more = fold.open));
      body.push(fold);
    }
    return el("li", { class: "suggestion", "data-key": key }, el("details", {}, head, ...body));
  }

  type Button = (act: string, text: string, on: () => void, more?: Record<string, string>, off?: boolean) => HTMLElement;

  /** 여러 번 썼으면 앞뒤 글을 오가는 단추 */
  function turnsOf(key: string, s: SuggestItem): HTMLElement | null {
    const all = readable(s);
    if (all.length < 2) return null;
    const i = all.indexOf(current(s));
    const step = (act: string, text: string, to: number) => {
      const off = to < 0 || to >= all.length;
      const b = el("button", { type: "button", class: "link", "data-act": act, "aria-disabled": String(off) }, text);
      b.addEventListener("click", () => {
        if (off) return;
        stateOf(key).at = all[to];
        draw();
      });
      return b;
    };
    return el("p", { class: "suggest-turns" }, step("older", "앞의 글", i - 1), ` ${i + 1}/${all.length} `, step("newer", "다음 글", i + 1));
  }

  function actionsOf(key: string, v: SuggestVersion, id: string, button: Button): HTMLElement {
    const u = stateOf(key);
    const off = button("off", "치우기", () => void dismiss(key, true), { class: "link", title: "다시 추천하지 않습니다", "aria-label": `치우기: ${v.what}` });
    if (!v.text) {
      return el("div", { class: "suggest-actions" }, button("write", "글로 써 보기", () => void rewrite(key, ""), { class: "primary" }, u.making), off);
    }
    return el(
      "div",
      { class: "suggest-actions" },
      button("insert", "본문에 넣기", () => void insert(key, false), {
        class: "primary suggest-insert", "aria-describedby": id,
        title: v.after ? `이 문단 뒤에 넣습니다: ${v.tail}` : "커서가 있는 문단 뒤에 넣습니다(커서를 둔 적이 없으면 글 끝에)",
      }),
      button("other", "다르게", () => void rewrite(key, ""), {}, u.making),
      button("short", "더 짧게", () => void rewrite(key, "더 짧게"), {}, u.making),
      off,
    );
  }

  /** 고칠 말을 적는 칸 */
  function askOf(key: string, v: SuggestVersion): HTMLElement {
    const u = stateOf(key);
    const ask = el("textarea", {
      class: "suggest-ask", rows: "1", "data-act": "ask", placeholder: "어떻게 고칠까요? 예: 더 담담하게", "aria-label": `어떻게 고칠지: ${v.what}`,
    }) as HTMLTextAreaElement;
    ask.value = u.ask ?? "";
    ask.readOnly = !!u.making;
    ask.addEventListener("input", () => (u.ask = ask.value));
    ask.addEventListener("keydown", (e) => {
      // 한글 조합 중의 Enter는 글자를 확정하는 것이다
      if (e.key !== "Enter" || e.shiftKey || e.isComposing || e.keyCode === 229) return;
      e.preventDefault();
      if (ask.value.trim()) void rewrite(key, ask.value.trim());
    });
    return ask;
  }

  function basisOf(key: string, v: SuggestVersion): HTMLElement {
    return el(
      "ul",
      { class: "suggest-basis", "aria-label": "근거" },
      ...v.basis.map((b, i) => {
        const text = el("span", { class: "two-lines" }, el("span", { class: "kind" }, KIND[b.kind]), " ", b.title ? `${b.title}: ` : "", b.text);
        if (!b.range && !b.card) return el("li", { title: b.text }, text);
        const title = `${b.text}\n\n누르면 ${b.card ? "정보 칸의 이 자료로" : "본문의 이 문단으로"} 갑니다`;
        const to = el("button", { type: "button", "data-act": `basis${i}`, title }, text);
        to.addEventListener("click", () => (b.card ? showCard(b.card) : void visit(key, (w) => w.basis[i]?.range)));
        return el("li", {}, to);
      }),
    );
  }

  /** 본문의 그 문단 끝으로 간다. 문단을 고르지는 않는다: 이어 친 글이 그 문단을 지우게 된다 */
  async function visit(key: string, where: (v: SuggestVersion) => backend.Range | null | undefined) {
    const v = await fresh().catch(() => null);
    const s = find(v, key);
    const range = s && where(s.versions[current(s)]);
    if (range) jump(d, [range[1], range[1]]);
  }

  /** 정보 칸의 그 카드로 간다 */
  function showCard(id: string) {
    d.show("panel");
    if (!reveal(id)) d.notice("그 자료는 목록에 더는 없습니다");
  }

  async function insert(key: string, atCursor: boolean) {
    if (inserting) return;
    inserting = true;
    const seq = d.seq();
    try {
      // 넣을 글은 보고 있던 것이다. 그사이 다시 쓴 글이 왔어도 바꾸지 않는다
      const mine = find(view, key);
      const n = mine && current(mine);
      const now = await fresh();
      if (seq !== d.seq()) return;
      const s = find(now, key);
      if (s?.placed) return void (await refresh("stay")); // 빠르게 두 번 눌렀다. 이미 본문에 있다
      const v = n === undefined || n === null ? undefined : s?.versions[n];
      if (!v?.text || v.make === null) return d.notice("넣지 못했습니다. 잠시 뒤에 다시 눌러 주세요");
      // 화면이 보이던 자리를 그사이 잃었으면(그 문단을 고쳐 썼다) 커서 자리에 말없이 넣지 않는다
      if (!atCursor && !v.after && mine!.versions[n!]?.after) {
        await refresh("stay");
        return d.notice("그 문단이 바뀌어 넣을 자리를 다시 보였습니다. 보고 다시 눌러 주세요");
      }
      const at = d.moved() ? d.view.state.selection.main.head : d.view.state.doc.length;
      const p = placeText(d.view.state.doc, atCursor ? null : v.after, at, v.text);
      d.view.dispatch({
        changes: { from: p.from, insert: p.insert },
        selection: { anchor: p.select[0], head: p.select[1] },
        userEvent: "input.ai",
        // 바로 이어 친 글과 한 묶음이 되면 ⌘Z 한 번에 둘 다 사라진다
        annotations: [aiMake.of(v.make), isolateHistory.of("full")],
        effects: EditorView.scrollIntoView(EditorSelection.range(p.from, p.from + p.insert.length), { y: "nearest", yMargin: 48 }),
      });
      d.view.focus();
      d.notice(`본문에 넣었습니다. ${MOD}Z로 되돌립니다`);
      await refresh("stay");
    } catch (e) {
      d.notice(`넣지 못했습니다: ${e}`);
    } finally {
      inserting = false;
    }
  }

  async function rewrite(key: string, ask: string) {
    const u = stateOf(key);
    const s = find(view, key);
    if (!s || u.making) return;
    const seq = d.seq();
    u.making = true;
    u.failed = undefined;
    draw();
    let error = "";
    try {
      await d.flush();
      await backend.rewriteSuggestion(s.event, s.index, current(s), ask, here());
    } catch (e) {
      error = String(e);
    }
    if (seq !== d.seq()) return;
    d.paint(`suggest ${key}`, () => {
      u.making = false;
      u.failed = error;
      if (error) return draw();
      answered = Date.now();
      u.at = undefined; // 새로 쓴 글을 보인다
      if (u.ask?.trim() === ask) u.ask = "";
      void refresh("stay").then(draw);
    });
  }

  async function dismiss(key: string, off: boolean) {
    const s = find(view, key);
    if (!s) return;
    const seq = d.seq();
    try {
      await backend.dismissSuggestion(s.event, s.index, off);
      if (seq !== d.seq()) return;
      stateOf(key).off = off ? Date.now() : undefined;
      await refresh("stay");
    } catch (e) {
      d.notice(`${off ? "치우지" : "되돌리지"} 못했습니다: ${e}`);
    }
  }

  go.addEventListener("click", async () => {
    if (!d.opened() || !view || go.getAttribute("aria-disabled") === "true") return;
    const seq = d.seq();
    const from = shown();
    asked = seq;
    failed = "";
    draw();
    let error = "";
    try {
      await d.flush();
      await backend.suggestNow(here());
    } catch (e) {
      error = String(e);
    }
    if (asked === seq) asked = -1;
    if (seq !== d.seq()) return void refresh(); // 그사이 글을 다시 열었다. 같은 글이면 답이 와 있다
    d.paint("suggest now", () => {
      failed = error;
      draw();
      // 기다리는 사이 다른 묶음이 그려졌으면(저절로 온 것이 먼저 왔다) 그것을 읽는 중이다
      void refresh(error || shown() !== from || (view && busyWith(view)) ? "stay" : "new");
    });
  });
  more.addEventListener("click", async () => {
    await refresh("new");
    panel.querySelector<HTMLElement>("#suggest summary")?.focus();
  });

  /** 앱에 알린 것. 이 칸을 닫아 두면 저절로 추천도 쉰다(안 보는 글에 하루 몫을 쓰지 않는다) */
  let sent: boolean | null = null;
  async function sendAuto() {
    const on = auto.checked && !panel.hidden;
    if (on === sent) return;
    sent = on;
    try {
      await backend.setSuggesting(on);
    } catch (e) {
      sent = null;
      d.notice(`자동 추천을 바꾸지 못했습니다: ${e}`);
    }
  }
  new MutationObserver(() => void sendAuto()).observe(panel, { attributeFilter: ["hidden"] });
  auto.addEventListener("change", () => {
    localStorage.setItem(AUTO_KEY, auto.checked ? "1" : "0");
    void sendAuto().then(() => refresh("stay"));
  });
  void sendAuto(); // 앱은 화면이 알려 줄 때까지 저절로 추천하지 않는다

  return {
    refresh,
    /** 보고 있는 첫 추천(`key`)이 이어질 문단의 자리. 여백이 그 높이에서 시작한다 */
    anchor(): { key: string; at: number | null } | null {
      const s = view?.items.find((s) => seen(s) && !s.placed);
      return s ? { key: keyOf(s), at: s.versions[current(s)].after?.[0] ?? null } : null;
    },
    /** 다른 글을 열었다 */
    clear() {
      view = null;
      ui = new Map();
      drawn = new Map();
      failed = "";
      touched = answered = 0;
      sync($("suggest"), []);
      $("suggest-past").hidden = true;
      $("suggest-status").textContent = "";
      go.hidden = false;
      more.hidden = true;
    },
  };
}
