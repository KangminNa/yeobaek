// AI 추천 칸(suggest.rs): AI가 다음에 이어질 글을 여기에 쓴다. 본문은 "본문에 넣기"를 눌러야 바뀐다.
//
// - 추천 글은 써줘의 미리보기와 같다(점선은 아직 본문이 아니라는 뜻). 같은 요청 번호로 넣고, 앱이 같은 글인지 확인해 AI가 쓴 글로 남긴다.
// - 넣을 자리는 AI가 이어 쓴 문단 바로 뒤다. 그 문단의 끝을 글 앞에 보인다. 커서 자리에 넣을 수도 있다(place.ts).
// - 넣었는지는 화면이 기억하지 않는다. 앱이 본문의 작성 출처에서 찾는다. 되돌리면 다시 넣을 수 있다.
// - 이 칸을 보고 있는 동안에는 저절로 온 추천으로 바꾸지 않는다. 보이는 것이 그대로인 추천은 다시 그리지 않는다(적던 말과 초점이 남는다).
// - 자리는 누를 때마다 앱에서 다시 받는다. 그사이 쓴 글만큼 밀렸을 수 있다.
// - 근거는 모델의 글이 아니라 앱이 보낸 재료다. 바깥 글이 섞이므로 늘 textContent로 넣는다(innerHTML 금지).

import { isolateHistory } from "@codemirror/commands";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

import type { SuggestBasis, SuggestItem, SuggestVersion, SuggestView } from "./backend";
import * as backend from "./backend";
import { $, type Desk, MOD, cursor, jump } from "./desk";
import { aiMake } from "./input";
import { el } from "./panel";
import { TODO, placeText, splitSources, tailOf } from "./place";

const KIND: Record<SuggestBasis["kind"], string> = {
  purpose: "목적",
  missing: "목적에만 있는 낱말",
  paragraph: "내 문단",
  here: "지금 문단",
  card: "모은 자료",
  library: "서재",
  pin: "결정",
};
const ABOUT = "AI가 목적, 쓴 글, 모은 자료를 보고 다음에 이어질 글을 여기에 씁니다. 본문에 넣기를 눌러야 본문이 됩니다.";
const AUTO = "쓰다가 멈추면 저절로 옵니다.";
const SENT = "목적, 본문, 모은 자료, 서재에서 찾은 조각을 AI에 보냈습니다. 계속 쓰셔도 됩니다.";
const RUNNING = "쓰다가 멈춘 사이 AI가 추천 글을 쓰고 있습니다.";

/** 추천 하나를 어떻게 보고 있나. 글을 열면 비운다 */
interface Ui {
  /** 사용자가 펴거나 접었다. 본문에 넣은 뒤에는 따로 센다(넣으면 접히고, 되돌리면 전처럼 보인다) */
  open?: boolean;
  openPlaced?: boolean;
  /** 보고 있는 글(versions의 차례). 없으면 마지막 것 */
  at?: number;
  /** 다시 쓰는 중 */
  making?: boolean;
  /** 다시 쓰지 못한 까닭 */
  failed?: string;
  /** 고쳐 달라고 적던 말 */
  ask?: string;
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

/** 자식을 `nodes`로 맞춘다. 제자리에 있는 것은 건드리지 않는다 */
function sync(parent: Element, nodes: Element[]) {
  for (const c of [...parent.children]) if (!nodes.includes(c)) c.remove();
  nodes.forEach((n, i) => parent.children[i] === n || parent.insertBefore(n, parent.children[i] ?? null));
}

export function createSuggest(d: Desk) {
  /** 멈추면 저절로 추천. 이 컴퓨터에 남긴다. 끄지 않았으면 켜져 있다 */
  const AUTO_KEY = "yeobaek.suggest";
  const auto = $("suggest-auto") as HTMLInputElement;
  auto.checked = localStorage.getItem(AUTO_KEY) !== "0";
  const panel = $("suggest-panel");
  const go = $("suggest-go");

  let view: SuggestView | null = null;
  /** 넣을 자리 앞 문단의 끝. 자리를 받은 그 본문에서 떼어 둔다(그리는 때에는 본문이 달라졌을 수 있다) */
  const tails = new WeakMap<SuggestVersion, string>();
  let ui = new Map<string, Ui>();
  /** 그려 둔 추천과 그때 보인 것 */
  let drawn = new Map<string, { sign: string; li: HTMLElement }>();
  /** 누른 추천을 기다리는 중 */
  let busy = false;
  let failed = "";
  let inserting = false;
  /** 이 칸을 마지막으로 만진 때. 나가면 0 */
  let touched = 0;

  for (const e of ["pointermove", "pointerdown", "wheel", "keydown"]) panel.addEventListener(e, () => (touched = Date.now()), { passive: true });
  panel.addEventListener("pointerleave", () => (touched = 0));
  panel.addEventListener("focusout", (e) => {
    if (!panel.contains(e.relatedTarget as Node | null)) touched = 0;
  });
  /** 이 칸을 보고 있나: 본문보다 여기를 나중에 만졌거나, 고칠 말을 적는 중 */
  const looking = () => touched > d.typedAt() || !!document.activeElement?.matches(".suggest-ask");

  const stateOf = (key: string) => {
    if (!ui.has(key)) ui.set(key, {});
    return ui.get(key)!;
  };
  const find = (v: SuggestView | null, key: string) => v && [...v.items, ...v.past].find((s) => keyOf(s) === key);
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
        const v = await backend.suggestView();
        if (seq === d.seq() && d.view.state.doc === doc) return v;
      }
      await new Promise((r) => setTimeout(r, 50));
    }
    return null;
  }

  /** 지금 글 기준으로 다시 받는다(AI를 부르지 않는다). `mine`이 아니면 저절로 온 것이라 이 칸을 보고 있는 동안 기다린다 */
  async function refresh(mine = false) {
    if (!d.opened()) return;
    try {
      const v = await fresh();
      if (v) show(v, mine);
    } catch {
      // 다음 멈춤에 다시 그린다
    }
  }

  function show(v: SuggestView, mine: boolean) {
    const doc = d.view.state.doc;
    for (const w of [...v.items, ...v.past].flatMap((s) => s.versions)) if (w.after && w.text) tails.set(w, tailOf(doc, w.after));
    const take = () => {
      if (v.done?.at !== view?.done?.at) failed = ""; // 그 뒤에 새 추천이 왔다
      view = v;
      draw();
    };
    d.paint("suggest", take, mine ? undefined : looking);
  }

  function statusText(v: SuggestView): string {
    if (busy) return SENT;
    if (v.running) return RUNNING;
    if (failed) return `추천받지 못했습니다: ${failed.replace(/\.$/, "")}.${v.items.length ? " 아래는 지난번 추천입니다." : ""}`;
    if (v.short) return v.short;
    if (!v.done) return auto.checked ? `${ABOUT} ${AUTO}` : ABOUT;
    return v.items.length ? `AI(${v.done.model})가 썼습니다 · ${time(v.done.at)}` : "남은 추천이 없습니다.";
  }

  function draw() {
    const v = view;
    if (!v) return;
    go.textContent = busy ? "쓰는 중…" : v.done ? "다시 추천받기" : "추천받기";
    go.setAttribute("aria-disabled", String(busy || v.short !== null));
    $("suggest-status").textContent = statusText(v);
    $("suggest-rest").textContent = auto.checked && v.resting ? v.resting : "";
    sync($("suggest"), v.items.map((s, i) => itemOf(s, i === 0)));
    const past = $("suggest-past");
    past.hidden = !v.past.length;
    sync(past.querySelector("ul")!, v.past.map((s) => itemOf(s, false)));
  }

  /** 추천 하나. 보이는 것이 그대로면 그려 둔 것을 쓴다. `open`은 사용자가 여닫지 않았을 때 펼칠지(넣은 것은 접는다) */
  function itemOf(s: SuggestItem, open: boolean): HTMLElement {
    const key = keyOf(s);
    const u = stateOf(key);
    const n = current(s);
    const v = s.versions[n];
    const tail = (!s.placed && tails.get(v)) || "";
    const basis = v.basis.map((b) => [b.kind, b.title, b.text, !!b.range, b.card]);
    const sign = JSON.stringify([v.what, v.why, v.text, tail, basis, s.placed, n, readable(s), u.making, u.failed]);
    const old = drawn.get(key);
    const same = old?.sign === sign;
    const li = same ? old.li : build(key, s, v, tail);
    const box = li.querySelector("details")!;
    const want = s.placed ? !!u.openPlaced : (u.open ?? open);
    if (box.open !== want) box.open = want;
    if (same) return li;
    const on = document.activeElement;
    const act = on instanceof HTMLElement && old?.li.contains(on) ? on.dataset.act : undefined;
    old?.li.replaceWith(li);
    drawn.set(key, { sign, li });
    if (act) (li.querySelector<HTMLElement>(`[data-act="${act}"]`) ?? li.querySelector("summary"))?.focus();
    return li;
  }

  function build(key: string, s: SuggestItem, v: SuggestVersion, tail: string): HTMLElement {
    const u = stateOf(key);
    const id = `suggest-${key.replace(":", "-")}`;
    /** `act`는 다시 그린 뒤 초점을 돌려줄 자리의 이름. 못 누르는 동안에도 초점은 남긴다 */
    const button = (act: string, text: string, on: () => void, more: Record<string, string> = {}, off = false) => {
      const b = el("button", { type: "button", "data-act": act, "aria-disabled": String(off), ...more }, text);
      b.addEventListener("click", () => off || on());
      return b;
    };

    const head = el("summary", {}, el("strong", { class: "suggest-what" }, v.what), s.placed ? el("span", { class: "suggest-placed" }, "본문에 넣음") : null);
    head.addEventListener("click", () => (u[s.placed ? "openPlaced" : "open"] = !(head.parentElement as HTMLDetailsElement).open));
    const body: (HTMLElement | null)[] = [el("p", { class: "suggest-why" }, v.why)];

    if (v.text && !s.placed) {
      const before = tail
        ? button("tail", "", () => void visit(key, (w) => w.after), { class: "suggest-tail", title: "이 문단 바로 뒤에 넣습니다. 누르면 그 문단으로 갑니다" })
        : el("p", { class: "suggest-tail" }, "커서가 있는 문단 뒤에 넣습니다");
      if (tail) before.append(el("span", { class: "tag" }, "내 글"), tail);
      const [own, sources] = splitSources(v.text);
      body.push(
        el(
          "div",
          { class: "suggest-text" },
          before,
          el("p", { id }, el("span", { class: "tag ai" }, "AI"), ...marked(own)),
          sources ? el("p", { class: "suggest-sources" }, sources) : null,
        ),
      );
    }
    const note = u.making ? "다시 쓰는 중… 계속 쓰셔도 됩니다." : u.failed ? `다시 쓰지 못했습니다: ${u.failed}` : "";
    if (!s.placed) body.push(note ? el("p", { class: "suggest-note" }, note) : null, turnsOf(key, s), actionsOf(key, v, id, button));
    body.push(basisOf(key, v));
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
    const off = button("off", "치우기", () => void dismiss(key), { class: "link", title: "다시 추천하지 않습니다", "aria-label": `치우기: ${v.what}` });
    if (!v.text) {
      return el("div", { class: "suggest-actions" }, el("div", {}, button("write", "글로 써 보기", () => void rewrite(key, ""), {}, u.making), off));
    }
    const ask = el("textarea", {
      class: "suggest-ask", rows: "1", "data-act": "ask", placeholder: "예: 더 담담하게", "aria-label": `어떻게 고칠지: ${v.what}`,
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
    return el(
      "div",
      { class: "suggest-actions" },
      el(
        "div",
        {},
        button("insert", "본문에 넣기", () => void insert(key, false), { class: "suggest-insert", "aria-describedby": id }),
        v.after ? button("here", "커서 자리에 넣기", () => void insert(key, true), { class: "link", title: "커서가 있는 문단 뒤에 넣습니다" }) : null,
        off,
      ),
      el(
        "div",
        {},
        el("span", { class: "muted" }, "고치기"),
        button("other", "다르게", () => void rewrite(key, ""), { class: "chip" }, u.making),
        button("short", "더 짧게", () => void rewrite(key, "더 짧게"), { class: "chip" }, u.making),
        ask,
      ),
    );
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

  /** 본문의 그 문단으로 간다 */
  async function visit(key: string, where: (v: SuggestVersion) => backend.Range | null | undefined) {
    const v = await fresh().catch(() => null);
    const s = find(v, key);
    const range = s && where(s.versions[current(s)]);
    if (range) jump(d, range);
  }

  /** 정보 칸의 그 카드로 간다 */
  function showCard(id: string) {
    d.show("panel");
    const card = [...$("cards").querySelectorAll<HTMLElement>(".card")].find((c) => c.dataset.id === id);
    if (!card) return d.notice("그 자료는 모은 것에 더 보이지 않습니다");
    for (const c of $("cards").querySelectorAll(".picked")) c.classList.remove("picked");
    card.classList.add("picked");
    card.scrollIntoView({ block: "nearest" });
  }

  async function insert(key: string, atCursor: boolean) {
    if (inserting) return;
    inserting = true;
    const seq = d.seq();
    try {
      // 넣을 글은 보고 있던 것이다. 그사이 다시 쓴 글이 왔어도 바꾸지 않는다
      const seen = find(view, key);
      const n = seen && current(seen);
      const now = await fresh();
      if (seq !== d.seq()) return;
      const v = n === undefined || n === null ? undefined : find(now, key)?.versions[n];
      if (!v?.text || v.make === null) return d.notice("넣지 못했습니다. 잠시 뒤에 다시 눌러 주세요");
      const p = placeText(d.view.state.doc, atCursor ? null : v.after, d.view.state.selection.main.head, v.text);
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
      await refresh(true);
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
      u.at = undefined; // 새로 쓴 글을 보인다
      if (u.ask?.trim() === ask) u.ask = "";
      void refresh(true).then(draw);
    });
  }

  async function dismiss(key: string) {
    const s = find(view, key);
    if (!s) return;
    const seq = d.seq();
    try {
      await backend.dismissSuggestion(s.event, s.index);
      if (seq !== d.seq()) return;
      const had = drawn.get(key)?.li.contains(document.activeElement);
      await refresh(true);
      if (had) (panel.querySelector<HTMLElement>("#suggest summary") ?? go).focus();
    } catch (e) {
      d.notice(`치우지 못했습니다: ${e}`);
    }
  }

  go.addEventListener("click", async () => {
    if (!d.opened() || busy || !view || view.short) return;
    const seq = d.seq();
    busy = true;
    failed = "";
    draw();
    let error = "";
    try {
      await d.flush();
      await backend.suggestNow(here());
    } catch (e) {
      error = String(e);
    }
    busy = false;
    if (seq !== d.seq()) return void refresh(); // 다른 글을 열었다: 그 글의 단추를 풀어 준다
    d.paint("suggest now", () => {
      failed = error;
      draw();
      void refresh(true);
    });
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
      d.notice(`저절로 추천을 바꾸지 못했습니다: ${e}`);
    }
  }
  new MutationObserver(() => void sendAuto()).observe(panel, { attributeFilter: ["hidden"] });
  auto.addEventListener("change", () => {
    localStorage.setItem(AUTO_KEY, auto.checked ? "1" : "0");
    void sendAuto().then(() => refresh(true));
  });
  void sendAuto(); // 앱은 화면이 알려 줄 때까지 저절로 추천하지 않는다

  return {
    refresh,
    /** 다른 글을 열었다 */
    clear() {
      view = null;
      ui = new Map();
      drawn = new Map();
      failed = "";
      touched = 0;
      sync($("suggest"), []);
      $("suggest-past").hidden = true;
      $("suggest-status").textContent = "";
      go.hidden = false;
    },
  };
}
