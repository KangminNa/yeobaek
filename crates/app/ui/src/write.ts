// AI 쓰기 칸. 부를 때만 쓴다(저절로 쓴 추천 글은 가운데 칸에만 온다: suggest.ts).
//
// 부르는 법(main.ts): 빈 줄에서 Space, Mod-J, 글을 선택하면 뜨는 "AI" 버튼(또는 선택하고 `/`).
// 빈 줄 Space로 열었는데 아무것도 적지 않고 Space를 또 누르면 칸을 닫고 공백을 넣는다(들여쓰기).
// "웹에서 찾기"를 켜면 웹을 찾아 쓰고 [n]으로 출처를 단다. 앱이 확인한 출처만 남고, 모은 것에도 쌓인다.
// 요청을 보내면 미리보기가 칸 안(점선)에만 뜬다. 본문은 넣기를 눌러야 바뀐다.
// 넣기는 `input.ai` 트랜잭션에 요청 번호를 달아 보낸다. 앱이 미리보기와 같은 글인지 확인하고 작성 출처에 AI로 남긴다.
// 미리보기가 있는 채로 또 요청하면 그 미리보기를 이어서 고친다("더 짧게").
// 블록: 쓰는 칸에서 `/도표 …`, `/표 …`, `/인용 …`을 보내면 미리보기 대신 그 자리에 블록이 생기고(main.ts),
// 계속 쓰는 동안 채워진다. 블록에는 글이 아니라 데이터가 들어간다.
// 글은 늘 textContent로 넣는다.

import { isolateHistory } from "@codemirror/commands";
import type { ChangeDesc } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";

import * as backend from "./backend";
import { aiMake } from "./input";
import { el, renderContext } from "./panel";

export type Mode = "write" | "edit";
/** 어떻게 열었나. space면 빈 칸에서 Space를 다시 누를 때 공백으로 돌려준다 */
export type Trigger = "space" | "key" | "button";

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
  /** 칸을 열 때마다 는다. 그사이 닫거나 다시 열었으면 온 답을 버린다 */
  let seq = 0;
  let trigger: Trigger = "key";
  /** 웹에서 찾아 쓰기. 마지막 선택을 기억한다(처음엔 켬) */
  let research = localStorage.getItem(RESEARCH_KEY) !== "off";

  const titleText = el("span");
  const webBtn = el("button", { type: "button", class: "web" }, "웹에서 찾기") as HTMLButtonElement;
  const title = el("p", { class: "write-title" }, titleText, webBtn);
  const shown = el("div", { class: "write-preview", "aria-live": "polite" });
  const cited = el("p", { class: "write-sources" });
  const insertBtn = el("button", { type: "button", class: "primary" }, "넣기") as HTMLButtonElement;
  const againBtn = el("button", { type: "button" }, "다시") as HTMLButtonElement;
  const dropBtn = el("button", { type: "button" }, "버리기") as HTMLButtonElement;
  const actions = el("div", { class: "write-actions" }, insertBtn, againBtn, dropBtn);
  const box = el("textarea", { rows: "2", "aria-label": "AI에게 할 요청" }) as HTMLTextAreaElement;
  const quick = el("div", { class: "quick" });
  const chips = el("div", { class: "context", "aria-label": "이번 요청에 들어갈 맥락" });
  root.replaceChildren(title, shown, cited, actions, box, quick, chips);
  webBtn.addEventListener("mousedown", (e) => e.preventDefault());
  webBtn.addEventListener("click", () => {
    research = !research;
    localStorage.setItem(RESEARCH_KEY, research ? "on" : "off");
    draw();
  });
  root.hidden = true;
  chips.addEventListener("mousedown", (e) => e.preventDefault());
  quick.addEventListener("mousedown", (e) => e.preventDefault());

  function draw() {
    titleText.textContent = mode === "edit" ? `AI에게 고치기 · 선택한 글 ${selText.length}자` : "AI에게 쓰기";
    webBtn.setAttribute("aria-pressed", String(research));
    webBtn.title = research ? "웹을 찾아 쓰고 출처를 답니다" : "찾지 않고 본문 맥락만으로 씁니다";
    webBtn.disabled = waiting;
    shown.hidden = !preview && !waiting;
    if (waiting) shown.textContent = research ? "자료를 찾아 쓰는 중…" : "쓰는 중…";
    else if (preview?.error) shown.textContent = `만들지 못했습니다: ${preview.error}`;
    else shown.textContent = preview?.text ?? "";
    shown.classList.toggle("error", !!preview?.error && !waiting);
    const n = preview?.sources.length ?? 0;
    const lost = preview?.dropped ?? 0;
    cited.hidden = waiting || !preview?.text || (n === 0 && lost === 0);
    cited.textContent =
      `출처 ${n}개 확인` + (n ? " · 모은 것에 담았습니다" : "") + (lost ? ` · ${lost}개는 확인되지 않아 뺐습니다` : "");
    actions.hidden = !preview || waiting;
    insertBtn.disabled = !preview?.text;
    box.disabled = waiting;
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

  /** 넣을 자리 바로 아래에 띄운다 */
  function place() {
    if (!open) return;
    const at = mode === "edit" && sel ? sel[1] : anchor;
    const c = d.view.coordsAtPos(Math.min(at, d.view.state.doc.length));
    const content = d.view.contentDOM.getBoundingClientRect();
    if (!c) return;
    root.style.top = `${Math.round(c.bottom + 8)}px`;
    root.style.left = `${Math.round(content.left)}px`;
    root.style.width = `${Math.round(content.width)}px`;
  }

  async function refreshItems() {
    const s = seq;
    try {
      const got = await backend.writeContext(mode === "write" ? anchor : null, sel);
      if (s !== seq) return;
      items = got;
      drawChips();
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
    const s = seq;
    waiting = true;
    last = { instruction, previous };
    draw();
    await d.flush();
    let p: backend.Preview;
    try {
      p = await backend.make(instruction, mode === "write" ? anchor : null, sel, previous, [...excluded], research);
    } catch (e) {
      p = { id: -1, text: null, error: String(e), model: null, sources: [], dropped: 0 };
    }
    if (s !== seq) return; // 그사이 닫았다
    waiting = false;
    preview = p;
    if (p.text) box.value = "";
    if (p.sources.length) d.cardsChanged();
    draw();
    const on = document.activeElement;
    if (!on || on === document.body || root.contains(on)) box.focus(); // 다른 곳에서 쓰고 있으면 뺏지 않는다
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
      const text = before && !/\s/.test(before) ? ` ${preview.text}` : preview.text;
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
    waiting = false;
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

  return {
    /** 칸을 연다. write는 `at`에 새로 쓰고, edit는 `range`의 글을 고친다 */
    open(m: Mode, at: number, range: backend.Range | null, how: Trigger = "key") {
      seq += 1;
      trigger = how;
      open = true;
      mode = m;
      anchor = at;
      sel = m === "edit" ? range : null;
      selText = sel ? d.view.state.sliceDoc(sel[0], sel[1]) : "";
      items = [];
      excluded = new Set();
      preview = null;
      last = null;
      waiting = false;
      box.value = "";
      root.hidden = false;
      draw();
      box.focus();
      void refreshItems();
    },
    close,
    isOpen: () => open,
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
