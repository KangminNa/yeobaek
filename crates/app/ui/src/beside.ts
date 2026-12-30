// 같이 쓰기 칸(beside.rs): 왼쪽에서 내가 쓰는 동안 AI가 여기에 같은 주제로 자기 글을 이어 쓴다.
//
// - 글씨는 본문과 같다. 이 칸이 안 보이는 동안(다른 탭, 접은 옆 칸)에는 쉰다: 안 보는 글에 하루 몫을 쓰지 않는다.
// - 쓰는 중인 글은 온 대로 보인다. 다 쓰면 앱이 확인한 글로 바뀐다(출처 번호, [확인 필요]).
// - 본문은 "본문에 넣기"를 눌러야 바뀐다. 그 길은 추천 글과 같다(put.ts).
// - AI의 글과 바깥 글이 섞이므로 늘 textContent로 넣는다(innerHTML 금지).

import type { BesideTurn, BesideView } from "./backend";
import * as backend from "./backend";
import { $, type Desk } from "./desk";
import { el } from "./panel";
import { splitSources } from "./place";
import { putText, readFresh } from "./put";

const KEY = "yeobaek.beside";
const FIRST = "AI가 첫 문단을 준비합니다.";
const NEXT = "더 쓰면 AI도 이어 씁니다.";
const WRITING = "AI가 쓰는 중…";
/** 이만큼 아래에 있으면 끝을 보고 있는 것이다. 새 글을 따라간다 */
const NEAR = 40;

/** 쓰는 중인 글에서 재료 번호를 뺀다. 출처 번호는 다 쓴 뒤 앱이 매긴다. 쓰다 만 번호(`[4`)도 */
export const live = (text: string) => text.replace(/\s*\[\d+(?:\s*,\s*\d+)*\]/g, "").replace(/\s*\[[\d,\s]*$/, "");

const OFF = "켜면 내가 쓰는 동안 AI도 여기에 같은 주제로 글을 씁니다.";

/** `side`는 옆 칸(columns.ts) */
export function createBeside(d: Desk, side: { setBeside(on: boolean): void; seesAlong(): boolean; onChange(f: () => void): void }) {
  const box = $("beside-text");
  const status = $("beside-status");
  const toggle = $("show-beside");
  const again = $("beside-clear");
  let on = localStorage.getItem(KEY) === "1";
  let view: BesideView | null = null;
  let failed = "";
  let inserting = false;
  const drawn = new Map<number, { sign: string; node: HTMLElement }>();
  /** 쓰는 중인 문단 */
  const now = el("p", { class: "beside-live" });

  function setOn() {
    toggle.setAttribute("aria-pressed", String(on));
    toggle.textContent = on ? "끄기" : "같이 쓰기 켜기";
    if (!on) {
      again.hidden = true;
      status.textContent = OFF;
    }
    side.setBeside(on);
  }

  /** 끝을 보고 있었으면 바꾼 뒤에도 끝을 보인다. 위를 읽고 있었으면 그대로 둔다 */
  function follow(draw: () => void) {
    const end = box.scrollHeight - box.scrollTop - box.clientHeight < NEAR;
    draw();
    if (end) box.scrollTop = box.scrollHeight;
    atEnd = end;
  }
  // 자료를 펴면 칸이 낮아진다. 끝을 보고 있었으면 끝이 가려지지 않게
  let atEnd = true;
  box.addEventListener("scroll", () => (atEnd = box.scrollHeight - box.scrollTop - box.clientHeight < NEAR), { passive: true });
  new ResizeObserver(() => atEnd && (box.scrollTop = box.scrollHeight)).observe(box);

  function turnOf(t: BesideTurn): HTMLElement {
    const sign = JSON.stringify([t.text, t.placed]);
    const old = drawn.get(t.make);
    if (old?.sign === sign) return old.node;
    const [own, sources] = splitSources(t.text);
    const put = el("button", { type: "button", class: "link", title: "내가 그 대목을 쓰던 문단 뒤에 넣습니다" }, "본문에 넣기");
    put.addEventListener("click", () => void insert(t.make));
    const node = el(
      "div",
      { class: "beside-turn" },
      el("p", {}, own),
      sources ? el("p", { class: "beside-sources" }, sources) : null,
      t.placed ? el("span", { class: "beside-placed" }, "본문에 넣음") : put,
    );
    drawn.set(t.make, { sign, node });
    return node;
  }

  function draw() {
    const v = view;
    if (!v) return;
    follow(() => {
      const nodes: Element[] = v.turns.map(turnOf);
      if (v.running) nodes.push(now);
      else now.textContent = "";
      for (const c of [...box.children]) if (!nodes.includes(c)) c.remove();
      nodes.forEach((n, i) => box.children[i] === n || box.insertBefore(n, box.children[i] ?? null));
    });
    again.hidden = !v.turns.length;
    status.textContent = v.running ? WRITING : v.resting ?? v.short ?? (failed || (v.turns.length ? NEXT : FIRST));
  }

  /** 다시 받아 그린다(AI를 부르지 않는다). 본문을 쓰는 중에도 그린다: 이 칸은 쓰는 동안 보라고 켠 것이다 */
  async function refresh() {
    if (!on || !d.opened()) return;
    const seq = d.seq();
    try {
      const v = await backend.besideView();
      if (seq !== d.seq()) return;
      view = v;
      draw();
    } catch {
      // 다음에 다시 그린다
    }
  }

  async function insert(make: number) {
    if (inserting) return;
    inserting = true;
    const seq = d.seq();
    try {
      const t = (await readFresh(d, backend.besideView))?.turns.find((t) => t.make === make);
      if (seq !== d.seq()) return;
      if (!t) return d.notice("넣지 못했습니다. 잠시 뒤에 다시 눌러 주세요");
      if (!t.placed) putText(d, t.after, t.text, t.make);
      await d.flush();
      await refresh();
    } catch (e) {
      d.notice(`넣지 못했습니다: ${e}`);
    } finally {
      inserting = false;
    }
  }

  /** 앱에 알린 것 */
  let sent = false;
  async function tell() {
    const want = on && side.seesAlong();
    if (want === sent) return;
    sent = want;
    try {
      await null; // 켜 둔 채 앱을 열면 화면이 다 서기 전에 불린다(main.ts)
      await d.flush();
      await backend.setBeside(want);
      await refresh();
    } catch (e) {
      sent = !want;
      d.notice(`같이 쓰기를 바꾸지 못했습니다: ${e}`);
    }
  }

  toggle.addEventListener("click", () => {
    on = !on;
    failed = "";
    localStorage.setItem(KEY, on ? "1" : "0");
    setOn(); // 옆 칸이 바뀌면 tell을 부른다
  });
  again.addEventListener("click", async () => {
    try {
      failed = "";
      await d.flush();
      await backend.clearBeside();
      await refresh();
      d.view.focus();
    } catch (e) {
      d.notice(`새로 쓰지 못했습니다: ${e}`);
    }
  });
  side.onChange(() => void tell());
  setOn();

  return {
    refresh,
    /** 쓰는 중인 글이 왔다 */
    live(path: string, text: string) {
      if (!on || !d.opened() || path !== d.path()) return;
      if (!now.isConnected) follow(() => box.append(now));
      follow(() => (now.textContent = live(text)));
      status.textContent = WRITING;
    },
    /** 한 문단이 끝났다(실패했으면 까닭) */
    done(path: string | null, error: string | null) {
      if (path !== d.path()) return;
      failed = error ? `이번에는 쓰지 못했습니다(${error.replace(/^같이 쓰기: /, "")}). 더 쓰면 다시 해 봅니다.` : "";
      void refresh();
    },
    /** 다른 글을 열었다 */
    clear() {
      view = null;
      failed = "";
      drawn.clear();
      now.textContent = "";
      box.replaceChildren();
      status.textContent = on ? "" : OFF;
      again.hidden = true;
    },
  };
}
