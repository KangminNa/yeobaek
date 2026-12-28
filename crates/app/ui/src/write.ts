// AI 쓰기 칸. 부를 때만 쓴다(저절로 쓴 추천 글은 가운데 칸에만 온다: suggest.ts).
//
// 부르는 법(main.ts): 빈 줄에서 Space, Mod-J, 글을 선택하면 뜨는 "AI" 버튼(또는 선택하고 `/`).
// 빈 줄 Space로 열었는데 아무것도 적지 않고 Space를 또 누르면 칸을 닫고 공백을 넣는다(들여쓰기).
// "웹에서 찾기"를 켜면 웹을 찾아 쓰고 [n]으로 출처를 단다. 앱이 확인한 출처만 남고, 모은 것에도 쌓인다.
// 고치는 칸은 늘 끈 채로 연다(맞춤법에 웹을 찾지 않게).
// 기다리는 동안 "그만"이나 Esc로 멈춘다. 온 답은 버린다(이미 보낸 부탁은 뒤에서 끝난다).
// 기다리다 본문으로 돌아가면 칸은 본문 아래쪽의 한 줄로 접혀 쓰는 줄을 가리지 않는다. 답이 와도 "보기"를 눌러야 펼친다.
// 요청을 보내면 미리보기가 칸 안(점선)에만 뜬다. 본문은 넣기를 눌러야 바뀐다.
// 넣기는 `input.ai` 트랜잭션에 요청 번호를 달아 보낸다. 앱이 미리보기와 같은 글인지 확인하고 작성 출처에 AI로 남긴다.
// 미리보기가 있는 채로 또 요청하면 그 미리보기를 이어서 고친다("더 짧게").
// 블록: 쓰는 칸에서 `/도표 …`, `/표 …`, `/인용 …`을 보내면 미리보기 대신 그 자리에 블록이 생기고(main.ts),
// 계속 쓰는 동안 채워진다. 블록에는 글이 아니라 데이터가 들어간다.
// 글은 늘 textContent로 넣는다.

import { isolateHistory } from "@codemirror/commands";
import type { ChangeDesc } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

import * as backend from "./backend";
import { aiMake } from "./input";
import { el, renderContext } from "./panel";

export type Mode = "write" | "edit";
/** 어떻게 열었나. space면 빈 칸에서 Space를 다시 누를 때 공백으로 돌려준다 */
export type Trigger = "space" | "key" | "button";

/** 쓰는 줄, 창 끝과 두는 사이(px) */
const GAP = 8;
const RESEARCH_KEY = "yeobaek.research";

export interface WriterDeps {
  view: EditorView;
  /** 쌓인 편집을 앱에 먼저 보낸다(맥락이 지금 본문을 보게) */
  flush: () => Promise<void>;
  notice: (s: string) => void;
  /** 표시할 문단이 바뀌었다 */
  marksChanged: () => void;
  /** 찾아 쓴 출처가 모은 것에 쌓였다 */
  cardsChanged: () => void;
  /** 블록을 `at` 자리에 만든다. 칸은 바로 닫힌다 */
  makeBlock: (kind: backend.BlockKind, instruction: string, at: number, exclude: string[]) => void;
}

/** 블록 명령. 쓰는 칸에서만 */
const BLOCKS: Record<string, backend.BlockKind> = { 도표: "chart", 표: "table", 인용: "quote", 사진: "photo" };

/** `/도표 위치별 정확도` → ["chart", "위치별 정확도"]. 명령이 아니면 null */
export function blockCommand(s: string): [backend.BlockKind, string] | null {
  const m = /^\/(도표|표|인용|사진)(?:\s+([\s\S]*))?$/.exec(s.trim());
  return m ? [BLOCKS[m[1]], (m[2] ?? "").trim()] : null;
}

const QUICK: Record<Mode, string[]> = {
  write: ["이어쓰기", "앞 문단을 받는 한 문단", "요약 한 문단", "/도표", "/표", "/인용", "/사진"],
  edit: ["다듬기", "줄이기", "늘리기", "맞춤법", "영어로"],
};

/** 고른 글에서 앞뒤의 공백과 줄바꿈을 뺀 자리. 답은 앞뒤가 다듬어져 오므로 줄바꿈까지 바꾸면 다음 문단이 붙는다 */
function inner(text: string, [a, b]: backend.Range): backend.Range {
  if (!text.trim()) return [a, b];
  return [a + text.length - text.trimStart().length, b - (text.length - text.trimEnd().length)];
}

export function createWriter(root: HTMLElement, d: WriterDeps) {
  let open = false;
  let mode: Mode = "write";
  /** 넣을 자리(write) */
  let anchor = 0;
  /** 고칠 글의 자리와 그때의 글(edit) */
  let sel: backend.Range | null = null;
  let selText = "";
  let items: backend.ContextItem[] = [];
  let excluded = new Set<string>();
  let preview: backend.Preview | null = null;
  /** "다시"에 쓰는 마지막 요청 */
  let last: { instruction: string; previous: number | null } | null = null;
  let waiting = false;
  /** 기다리는 동안 본문으로 돌아가 쓰고 있다: 아래쪽 한 줄로 접는다 */
  let folded = false;
  /** 빈 줄에서 열었다. 그사이 그 자리에 이어 쓴 글은 넣을 글과 다른 문단이다 */
  let ownLine = false;
  /** 칸을 열 때마다 는다. 그사이 닫거나 다시 열었으면 온 답을 버린다 */
  let seq = 0;
  /** 보내거나 그만둘 때마다 는다. 그만둔 부탁의 답을 버린다 */
  let asked = 0;
  let trigger: Trigger = "key";
  /** 웹에서 찾아 쓰기. 마지막 선택을 기억한다(처음엔 켬) */
  let research = localStorage.getItem(RESEARCH_KEY) !== "off";
  /** 고치는 칸의 것. 기억하지 않는다 */
  let editResearch = false;
  const searching = () => (mode === "edit" ? editResearch : research);

  const titleText = el("span");
  const webBtn = el("button", { type: "button", class: "web" }, "웹에서 찾기") as HTMLButtonElement;
  const title = el("p", { class: "write-title" }, titleText, webBtn);
  const shown = el("div", { class: "write-preview", "aria-live": "polite" });
  const cited = el("p", { class: "write-sources" });
  const insertBtn = el("button", { type: "button", class: "primary" }, "넣기") as HTMLButtonElement;
  const againBtn = el("button", { type: "button" }, "다시") as HTMLButtonElement;
  const dropBtn = el("button", { type: "button" }, "버리기") as HTMLButtonElement;
  const stopBtn = el("button", { type: "button", title: "답을 기다리지 않습니다. 이미 보낸 부탁은 뒤에서 끝나고 답은 버립니다" }, "그만") as HTMLButtonElement;
  const viewBtn = el("button", { type: "button", class: "primary" }, "보기") as HTMLButtonElement;
  const actions = el("div", { class: "write-actions" }, viewBtn, insertBtn, againBtn, dropBtn, stopBtn);
  const box = el("textarea", { rows: "2", "aria-label": "AI에게 할 요청" }) as HTMLTextAreaElement;
  const quick = el("div", { class: "quick" });
  const chips = el("div", { class: "context", "aria-label": "이번 요청에 들어갈 맥락" });
  root.replaceChildren(title, shown, cited, actions, box, quick, chips);
  webBtn.addEventListener("mousedown", (e) => e.preventDefault());
  webBtn.addEventListener("click", () => {
    if (mode === "edit") editResearch = !editResearch;
    else {
      research = !research;
      localStorage.setItem(RESEARCH_KEY, research ? "on" : "off");
    }
    draw();
  });
  root.hidden = true;
  chips.addEventListener("mousedown", (e) => e.preventDefault());
  quick.addEventListener("mousedown", (e) => e.preventDefault());
  for (const b of [stopBtn, viewBtn]) b.addEventListener("mousedown", (e) => e.preventDefault());
  d.view.contentDOM.addEventListener("focus", () => {
    if (open && waiting) fold(true);
  });

  function draw() {
    titleText.textContent = mode === "edit" ? `AI에게 고치기 · 선택한 글 ${selText.length}자` : "AI에게 쓰기";
    webBtn.setAttribute("aria-pressed", String(searching()));
    webBtn.title = searching() ? "웹을 찾아 쓰고 출처를 답니다" : "찾지 않고 본문 맥락만으로 씁니다";
    webBtn.disabled = waiting;
    shown.hidden = !preview && !waiting;
    if (waiting) shown.textContent = searching() ? "자료를 찾아 쓰는 중…" : "쓰는 중…";
    else if (folded) shown.textContent = preview?.error ? "만들지 못했습니다" : "써 달라고 한 글이 왔습니다";
    else if (preview?.error) shown.textContent = `만들지 못했습니다: ${preview.error}`;
    else shown.textContent = preview?.text ?? "";
    shown.classList.toggle("error", !!preview?.error && !waiting);
    const n = preview?.sources.length ?? 0;
    const lost = preview?.dropped ?? 0;
    cited.hidden = waiting || !preview?.text || (n === 0 && lost === 0);
    cited.textContent =
      `출처 ${n}개 확인` + (n ? " · 모은 것에 담았습니다" : "") + (lost ? ` · ${lost}개는 확인되지 않아 뺐습니다` : "");
    actions.hidden = !preview && !waiting;
    root.classList.toggle("folded", folded);
    viewBtn.hidden = waiting || !folded;
    for (const b of [insertBtn, againBtn]) b.hidden = waiting || folded;
    dropBtn.hidden = waiting;
    stopBtn.hidden = !waiting;
    insertBtn.disabled = !preview?.text;
    box.readOnly = waiting; // disabled면 초점을 잃어 Esc를 못 받는다
    box.placeholder = preview?.text
      ? "이어서 고칠 것을 적으세요(예: 더 짧게). Esc로 닫습니다"
      : mode === "edit"
        ? "어떻게 고칠까요? Enter로 보내고 Esc로 닫습니다"
        : "무엇을 쓸까요? /도표 /표 /인용 /사진으로 블록을 만듭니다. Enter로 보내고 Esc로 닫습니다";
    quick.replaceChildren(
      ...QUICK[mode].map((q) => {
        const b = el("button", { type: "button", class: "chip" }, q) as HTMLButtonElement;
        b.disabled = waiting;
        // 블록 명령은 칸에 채우고 무엇을 만들지 이어 적게 한다
        b.addEventListener("click", () => {
          if (!q.startsWith("/")) return void send(q, null);
          box.value = `${q} `;
          box.focus();
        });
        return b;
      }),
    );
    drawChips();
    place();
  }

  function drawChips() {
    renderContext(chips, items, excluded, (key) => {
      if (excluded.has(key)) excluded.delete(key);
      else excluded.add(key);
      drawChips();
      d.marksChanged();
    });
  }

  const spot = () => d.view.coordsAtPos(Math.min(mode === "edit" && sel ? sel[1] : anchor, d.view.state.doc.length));

  function fold(on: boolean) {
    if (folded === on) return;
    folded = on;
    draw();
  }

  /** 접은 칸을 넣을 자리에 다시 펼친다. 그 자리가 창 밖이면 본문을 굴려 온다 */
  function unfold() {
    fold(false);
    box.focus();
    d.view.dispatch({ effects: EditorView.scrollIntoView(Math.min(anchor, d.view.state.doc.length), { y: "nearest", yMargin: 48 }) });
    requestAnimationFrame(makeRoom); // 굴린 뒤에 잰다
  }

  /** 넣을 자리 바로 아래에 띄운다. 창 아래로 넘치면 그만큼 올린다. 접었으면 본문 칸의 아래쪽에 */
  function place() {
    if (!open) return;
    const c = folded ? null : spot();
    const content = d.view.contentDOM.getBoundingClientRect();
    if (folded) {
      const pane = d.view.scrollDOM.getBoundingClientRect();
      root.style.left = `${Math.round(content.left)}px`;
      root.style.width = `${Math.round(content.width)}px`;
      root.style.top = `${Math.round(pane.bottom - root.offsetHeight - GAP)}px`;
      return;
    }
    if (!c) return;
    root.style.left = `${Math.round(content.left)}px`;
    root.style.width = `${Math.round(content.width)}px`; // 높이는 너비를 정한 뒤에 잰다
    const lowest = window.innerHeight - root.offsetHeight - GAP;
    root.style.top = `${Math.round(Math.max(GAP, Math.min(c.bottom + GAP, lowest)))}px`;
  }

  /** 칸이 쓰는 줄을 가리지 않게, 아래에 모자란 만큼 본문을 굴린다. 칸을 열 때, 보낼 때, 답이 왔을 때만 */
  function makeRoom() {
    const c = open && !folded && spot();
    if (!c) return;
    const scroller = d.view.scrollDOM;
    const short = c.bottom + root.offsetHeight + 2 * GAP - window.innerHeight;
    const room = c.top - scroller.getBoundingClientRect().top - GAP; // 쓰는 줄이 위로 사라지지 않을 만큼
    const by = Math.min(short, room);
    if (by > 0) scroller.scrollTop += by;
    place();
  }

  async function refreshItems() {
    const s = seq;
    try {
      const got = await backend.writeContext(mode === "write" ? anchor : null, sel);
      if (s !== seq) return;
      items = got;
      drawChips();
      makeRoom();
      d.marksChanged();
    } catch (e) {
      d.notice(`맥락을 읽지 못했습니다: ${e}`);
    }
  }

  async function send(instruction: string, previous: number | null) {
    instruction = instruction.trim();
    if (!open || waiting || !instruction) return;
    const block = mode === "write" && !preview ? blockCommand(instruction) : null;
    if (block) {
      if (!block[1]) return d.notice(`무엇을 만들지 /${backend.KIND_TEXT[block[0]]} 뒤에 적어 주세요`);
      const at = anchor;
      const ex = [...excluded];
      close();
      d.makeBlock(block[0], block[1], at, ex);
      return;
    }
    const mine = ++asked;
    waiting = true;
    folded = d.view.hasFocus; // 본문에 초점을 둔 채 단추로 보냈다
    last = { instruction, previous };
    draw();
    makeRoom();
    await d.flush();
    if (mine !== asked) return; // 보내기 전에 그만두었다
    let p: backend.Preview;
    try {
      p = await backend.make(instruction, mode === "write" ? anchor : null, sel, previous, [...excluded], searching());
    } catch (e) {
      p = { id: -1, text: null, error: String(e), model: null, sources: [], dropped: 0 };
    }
    if (p.sources.length) d.cardsChanged(); // 버린 답의 자료도 모은 것에 쌓였다
    if (mine !== asked) return; // 그사이 그만두거나 닫았다
    waiting = false;
    preview = p;
    if (p.text) box.value = "";
    draw();
    if (folded) return; // 쓰던 줄을 가리지 않는다
    makeRoom();
    const on = document.activeElement;
    if (!on || on === document.body || root.contains(on)) box.focus(); // 다른 곳에서 쓰고 있으면 뺏지 않는다
  }

  /** 기다리기를 그만둔다. 칸과 적은 말, 앞 미리보기는 그대로 있어 고쳐서 다시 보낼 수 있다 */
  function stop() {
    if (!waiting) return;
    asked += 1;
    waiting = false;
    draw();
    if (folded) unfold();
    else box.focus();
  }

  function insert() {
    if (!preview?.text) return;
    const v = d.view;
    // 바로 이어 친 글과 한 묶음이 되면 ⌘Z 한 번에 둘 다 사라진다
    const once = [aiMake.of(preview.id), isolateHistory.of("full")];
    if (mode === "edit" && sel) {
      if (v.state.sliceDoc(sel[0], sel[1]) !== selText) {
        d.notice("선택한 글이 그사이 바뀌어 넣지 않았습니다. 다시 선택해 주세요");
        return;
      }
      v.dispatch({
        changes: { from: sel[0], to: sel[1], insert: preview.text },
        selection: { anchor: sel[0] + preview.text.length },
        userEvent: "input.ai.edit",
        annotations: once,
      });
    } else {
      // 글자 바로 뒤면 띄어 쓴다(앞뒤 공백은 앱이 미리보기와 비교할 때 뺀다)
      const before = v.state.sliceDoc(Math.max(0, anchor - 1), anchor);
      const after = v.state.sliceDoc(anchor, anchor + 1);
      const text = (before && !/\s/.test(before) ? " " : "") + preview.text + (ownLine && after && after !== "\n" ? "\n\n" : "");
      v.dispatch({
        changes: { from: anchor, insert: text },
        selection: { anchor: anchor + text.length },
        userEvent: "input.ai",
        annotations: once,
      });
    }
    close();
  }

  function close() {
    if (!open) return;
    open = false;
    seq += 1;
    asked += 1;
    waiting = false;
    folded = false;
    preview = null;
    root.hidden = true;
    d.marksChanged();
    d.view.focus();
  }

  box.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
      return;
    }
    // 빈 줄 Space로 열었는데 쓰려던 게 공백이었다: 칸을 닫고 공백을 넣는다
    if (e.key === " " && trigger === "space" && box.value === "" && !preview && !waiting && !e.isComposing) {
      e.preventDefault();
      const at = anchor;
      close();
      d.view.dispatch({ changes: { from: at, insert: " " }, selection: { anchor: at + 1 }, userEvent: "input.type" });
      return;
    }
    // 한글 조합 중의 Enter는 글자를 확정하는 것이다
    if (e.key !== "Enter" || e.shiftKey || e.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    void send(box.value, preview?.text ? preview.id : null);
  });
  root.addEventListener("keydown", (e) => {
    if (e.key === "Escape") close();
  });
  insertBtn.addEventListener("click", insert);
  againBtn.addEventListener("click", () => last && void send(last.instruction, last.previous));
  dropBtn.addEventListener("click", close);
  stopBtn.addEventListener("click", stop);
  viewBtn.addEventListener("click", unfold);

  return {
    /** 칸을 연다. write는 `at`에 새로 쓰고, edit는 `range`의 글을 고친다 */
    open(m: Mode, at: number, range: backend.Range | null, how: Trigger = "key") {
      if (open && folded) return unfold(); // 새로 열면 기다리던 답을 잃는다
      seq += 1;
      asked += 1;
      trigger = how;
      open = true;
      mode = m;
      anchor = at;
      ownLine = d.view.state.doc.lineAt(at).length === 0;
      sel = m === "edit" && range ? inner(d.view.state.sliceDoc(...range), range) : null;
      editResearch = false;
      selText = sel ? d.view.state.sliceDoc(sel[0], sel[1]) : "";
      items = [];
      excluded = new Set();
      preview = null;
      last = null;
      waiting = false;
      box.value = "";
      root.hidden = false;
      draw();
      makeRoom();
      box.focus();
      void refreshItems();
    },
    close,
    isOpen: () => open,
    isFolded: () => folded,
    /** 접은 칸이 본문 아래쪽에서 가리는 높이. 쓰는 줄이 그 위로 오게 굴린다 */
    covers: () => (folded ? root.offsetHeight + 2 * GAP : 0),
    /** 본문에 표시할 맥락 문단(뺀 항목 제외) */
    marks: (): backend.Range[] => items.filter((c) => !excluded.has(c.key)).flatMap((c) => c.ranges ?? []),
    /** 본문이 바뀌면 자리를 따라 옮긴다 */
    map(changes: ChangeDesc) {
      if (!open) return;
      anchor = changes.mapPos(anchor, -1);
      if (sel) sel = [changes.mapPos(sel[0], 1), changes.mapPos(sel[1], -1)];
      items = items.map((c) =>
        c.ranges ? { ...c, ranges: c.ranges.map(([a, b]) => [changes.mapPos(a, 1), changes.mapPos(b, -1)] as backend.Range) } : c,
      );
      place();
    },
    place,
  };
}
