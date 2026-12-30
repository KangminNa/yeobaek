// 본문에서 찾기와 바꾸기(Mod-F). 찾는 일은 CodeMirror의 search가 하고, 여기서는 칸을 그린다.
//
// - 적은 글자 그대로 찾는다(정규식 없음). 영어 대소문자는 가리지 않는다.
// - 블록 자리 줄(`[[블록 3]]`)은 화면에 글자로 보이지 않으니 찾지도 바꾸지도 않는다(바꾸면 블록이 깨진다).
// - 바꾼 것은 `replace`로 기록한다: 사람이 고른 말이지만, 지워진 말을 "고민한 곳"으로 세지 않는다.

import {
  closeSearchPanel,
  findNext,
  findPrevious,
  getSearchQuery,
  openSearchPanel,
  replaceAll,
  replaceNext,
  search,
  SearchQuery,
  searchPanelOpen,
  setSearchQuery,
} from "@codemirror/search";
import { undo } from "@codemirror/commands";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView, keymap, type Panel, runScopeHandlers } from "@codemirror/view";

import { MARKER } from "./block-mark";
import { el } from "./panel";

const fold = (s: string) => s.normalize("NFKD").toLowerCase();

/** 찾을 것. 글자가 딱 맞는 곳만 찾는다("가"로 "각"의 앞부분을 찾지 않는다) */
export function queryOf(find: string, replace = ""): SearchQuery {
  const want = fold(find);
  return new SearchQuery({
    search: find,
    replace,
    literal: true,
    test: (match, state, from) => fold(match) === want && !MARKER.test(state.doc.lineAt(from).text),
  });
}

/** 찾은 곳 모두, 앞에서부터 */
export function matchesOf(state: EditorState, q: SearchQuery): { from: number; to: number }[] {
  if (!q.valid) return [];
  const out: { from: number; to: number }[] = [];
  const cursor = q.getCursor(state);
  for (let m = cursor.next(); !m.done; m = cursor.next()) out.push({ from: m.value.from, to: m.value.to });
  return out;
}

function findPanel(view: EditorView): Panel {
  const input = (label: string, more = {}) =>
    el("input", { type: "text", "aria-label": label, placeholder: label, autocomplete: "off", spellcheck: "false", ...more }) as HTMLInputElement;
  const button = (label: string, run: () => void, more = {}) => {
    const b = el("button", { type: "button", ...more }, label) as HTMLButtonElement;
    b.addEventListener("click", run);
    return b;
  };
  const find = input("찾을 말", { "main-field": "true" });
  const replace = input("바꿀 말");
  const count = el("span", { class: "find-count", role: "status" });
  let found: { from: number; to: number }[] = [];
  /** 이 칸에서 바꾼 뒤 아직 되돌리지 않은 횟수. 그동안 이 칸의 되돌리기는 본문을 되돌린다 */
  let replaced = 0;

  const move = (back: boolean) => (back ? findPrevious : findNext)(view);
  const all = () => {
    const n = found.length;
    if (!replaceAll(view)) return;
    replaced++;
    count.textContent = `${n}곳을 바꿨습니다`;
    keep(allBtn);
  };
  const one = () => {
    const before = view.state.doc;
    replaceNext(view); // 찾은 곳에 있지 않으면 먼저 그리로 간다
    if (view.state.doc !== before) replaced++;
    keep(oneBtn);
  };
  /** 누른 단추가 꺼지면(더 바꿀 곳이 없다) 초점을 잃어 되돌리기와 Esc가 듣지 않는다 */
  const keep = (b: HTMLButtonElement) => b.disabled && document.activeElement !== find && replace.focus();
  const prev = button("이전", () => move(true));
  const next = button("다음", () => move(false));
  const oneBtn = button("바꾸기", one);
  const allBtn = button("모두 바꾸기", all);
  // 양식의 submit으로 Enter를 받는다: 한글을 조합하던 Enter를 가리는 일은 브라우저가 한다
  let shift = false;
  const form = (run: () => void, ...body: HTMLElement[]) => {
    const f = el("form", { class: "find-row" }, ...body) as HTMLFormElement;
    // 보내기 단추가 없고 칸이 하나면 Enter가 submit을 낸다
    f.addEventListener("submit", (e) => {
      e.preventDefault();
      run();
    });
    return f;
  };
  const dom = el(
    "div",
    { class: "find", role: "search", "aria-label": "본문에서 찾기" },
    form(() => move(shift), find, count, prev, next, button("닫기", () => closeSearchPanel(view))),
    form(one, replace, oneBtn, allBtn),
  );

  const draw = () => {
    const q = getSearchQuery(view.state);
    found = matchesOf(view.state, q);
    const { from, to } = view.state.selection.main;
    const at = found.findIndex((m) => m.from === from && m.to === to);
    count.textContent = !q.valid ? "" : !found.length ? "없음" : at < 0 ? `${found.length}곳` : `${at + 1}/${found.length}`;
    for (const b of [prev, next, oneBtn, allBtn]) b.disabled = !found.length;
  };
  const ask = () => {
    replaced = 0;
    const q = queryOf(find.value, replace.value);
    const now = getSearchQuery(view.state);
    if (q.search !== now.search || q.replace !== now.replace || !now.test) view.dispatch({ effects: setSearchQuery.of(q) });
  };
  find.addEventListener("input", ask);
  replace.addEventListener("input", ask);
  dom.addEventListener("keydown", (e) => {
    shift = e.shiftKey;
    if (e.isComposing || e.keyCode === 229) return;
    const mod = (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey;
    if (replaced > 0 && mod && (e.code === "KeyZ" || e.key === "z")) {
      e.preventDefault();
      replaced--;
      undo(view);
    } else if (runScopeHandlers(view, e, "search-panel")) e.preventDefault();
  });

  const start = getSearchQuery(view.state);
  find.value = start.search;
  replace.value = start.replace;
  return {
    dom,
    top: true,
    // 초점은 openFind가 옮긴다. 여기는 편집기가 갱신하는 도중이라, 초점이 옮겨 가며 편집기를 부르는 곳이 있으면 오류가 난다
    mount: draw,
    update(u) {
      const asked = u.transactions.some((tr) => tr.effects.some((e) => e.is(setSearchQuery)));
      if (asked) {
        const q = getSearchQuery(u.state);
        // 조합 중인 칸의 값을 다시 넣으면 조합이 끊긴다. 다를 때만 넣는다
        if (find.value !== q.search) find.value = q.search;
        if (replace.value !== q.replace) replace.value = q.replace;
      }
      if (asked || u.docChanged || u.selectionSet) draw();
    },
  };
}

/** 찾는 칸을 연다(열려 있으면 그리로 간다). 고른 글이 한 줄이면 그 글을 찾는다 */
export function openFind(view: EditorView) {
  const { from, to } = view.state.selection.main;
  const picked = to - from <= 100 ? view.state.sliceDoc(from, to) : "";
  const before = getSearchQuery(view.state);
  openSearchPanel(view);
  // openSearchPanel이 고른 글로 만든 물음에는 바꿀 말과 거르개가 없다. 여기서 다시 정한다
  const find = picked.trim() && !picked.includes("\n") ? picked : before.search;
  view.dispatch({ effects: setSearchQuery.of(queryOf(find, before.replace)) });
  const input = view.dom.querySelector<HTMLInputElement>(".find [main-field]");
  input?.focus();
  input?.select();
}

export const finder: Extension = [
  search({
    top: true,
    literal: true,
    createPanel: findPanel,
    scrollToMatch: (r) => EditorView.scrollIntoView(r, { y: "nearest", yMargin: 80 }), // 앞뒤 줄도 보이게
  }),
  keymap.of([
    { key: "Mod-g", scope: "editor search-panel", preventDefault: true, run: again(findNext), shift: again(findPrevious) },
    { key: "F3", scope: "editor search-panel", preventDefault: true, run: again(findNext), shift: again(findPrevious) },
    // 써줘 칸이 열려 있으면 그 칸이 먼저 닫힌다(main.ts의 Escape가 앞에 있다)
    { key: "Escape", scope: "editor search-panel", run: (v) => searchPanelOpen(v.state) && closeSearchPanel(v) },
  ]),
  // 화면을 읽어 주는 말
  EditorState.phrases.of({
    "current match": "찾은 곳",
    "on line": "줄",
    "replaced match on line $": "$번째 줄에서 바꿨습니다",
    "replaced $ matches": "$곳을 바꿨습니다",
  }),
];

/** 찾을 말이 아직 없으면 칸을 연다 */
function again(run: (v: EditorView) => boolean) {
  return (v: EditorView) => {
    if (getSearchQuery(v.state).valid) return run(v) || true;
    if (!v.state.readOnly) openFind(v);
    return true;
  };
}
