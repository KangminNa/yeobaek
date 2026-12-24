// 여백 화면: 왼쪽부터 내가 쓰는 칸(편집기), AI가 추천 글을 쓰는 칸(대화도 여기), 정보 칸. 여닫기는 columns.ts.
// 편집은 모아서 1초마다 앱에 보낸다. 4초 동안 입력이 없으면 "멈춤"을 알리고(지우던 구간이 닫힌다), 고친 글이면 저장한다.
// 옆 칸은 타이핑 중에 바꾸지 않는다. 그리는 때는 셋이다: 글을 열 때, 입력이 멈췄을 때, 사용자가 옆 칸에서 무엇을 눌렀을 때.
// 누른 것의 답이 쓰는 중에 오면 맡아 두었다가 멈추면 그린다(Desk.paint).
// 자동 수집은 뒤에서 끝난다. 끝났을 때 입력이 멈춰 있으면 "모은 것"만 다시 그리고, 쓰는 중이면 다음 멈춤에 그린다.
// 새 카드를 알리는 소리, 깜빡임, 숫자 표시는 없다.
// AI 쓰기(write.ts): 빈 줄에서 Space, Mod-J, 글을 선택하면 뜨는 "AI" 버튼(또는 선택하고 `/`)으로 부른다.
// 칸이 열려 있는 동안은 그 칸의 맥락 문단을 표시한다.
// 기능마다 파일이 따로 있다: 추천 글 suggest.ts, 대화 chat.ts, 블록 blocks.ts, 검토 review.ts, 글만 읽기 reading.ts.
// 여기는 편집기, 열기, 기록, 저장, 닫기를 맡고, 그 기능들에게 desk.ts의 Desk를 빌려준다.

import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap, placeholder } from "@codemirror/view";

import * as backend from "./backend";
import { createBlocks } from "./blocks";
import { cardDrop } from "./card-drop";
import { createChat } from "./chat";
import { createColumns } from "./columns";
import { contextMarks } from "./context-mark";
import { createConvert } from "./convert";
import { $, type Desk } from "./desk";
import { applyEditor } from "./editor-style";
import type { Edit } from "./input";
import { createLibrary } from "./library";
import { purposeForm, renderCards, renderNow, renderPredictions, renderPurpose } from "./panel";
import { createReading } from "./reading";
import { recorder } from "./recorder";
import { createReview } from "./review";
import { createSetup } from "./setup";
import { createSources } from "./sources";
import { createSuggest } from "./suggest";
import { createWriter } from "./write";

const FLUSH_MS = 1_000;
const IDLE_MS = 4_000;

let queue: Edit[] = [];
let lastInput = 0;
/** 본문에 손으로 친 때. 넣은 AI 글은 치지 않는다. 본문을 떠나면 0 */
let lastTyped = 0;
/** 지금 선택은 사용자가 한 것이 아니라 추천 글을 넣으며 고른 빈칸이다 */
let blankPicked = false;
let idleSent = true;
let dirty = false;
let opened = false;
/** 편집기에 보이는 글 */
let docPath = "";
/** 다른 글을 여는 중. 그동안 쓴 글은 어느 쪽에도 남지 않으므로 받지 않는다 */
let opening = false;
let purpose: backend.PurposeView | null = null;
/** 글을 열 때마다 는다. 묻는 사이 다른 글을 열었으면 온 답을 그리지 않는다 */
let openSeq = 0;
/** 글을 연 뒤 커서를 옮기거나 썼다 */
let moved = false;
/** 쓰는 중에 온 알림. 다음 멈춤에 보인다 */
let pendingNotice = "";

/** 알림은 한 번만 보인다 */
function takeNotice(): string {
  const s = pendingNotice;
  pendingNotice = "";
  return s;
}

const isIdle = () => queue.length === 0 && Date.now() - lastInput >= IDLE_MS;

/** 쓰는 중에 온 옆 칸의 그림 */
const waiting = new Map<string, () => void>();
/** 본문을 쓰는 중: 초점이 본문에 있고 친 지 얼마 안 됐다 */
const writing = () => view.hasFocus && Date.now() - lastTyped < IDLE_MS;
/** 마우스를 누르고 있다. 그사이 옆 칸을 다시 그리면 눌린 단추가 갈려서 누른 것이 없던 일이 된다 */
let pressing = false;
window.addEventListener("pointerdown", (e) => (pressing = e.button === 0), true);
for (const type of ["pointerup", "pointercancel", "dragend", "pointermove"] as const) {
  window.addEventListener(
    type,
    (e) => {
      if (!pressing || (type === "pointermove" && e.buttons)) return;
      pressing = false;
      setTimeout(paintWaiting); // click이 먼저다
    },
    { capture: true, passive: true },
  );
}
function paintWaiting() {
  if (writing() || pressing) return;
  for (const [key, draw] of [...waiting]) {
    waiting.delete(key);
    try {
      draw();
    } catch (e) {
      reportError(e); // 그림 하나가 넘어져도 나머지와 기록은 이어진다
    }
  }
}

const desk: Desk = {
  get view() {
    return view;
  },
  opened: () => opened,
  seq: () => openSeq,
  path: () => docPath,
  idle: isIdle,
  typedAt: () => lastTyped,
  moved: () => moved,
  flush: () => flush(null),
  synced: async () => {
    await new Promise((r) => setTimeout(r)); // 방금 끝난 조합을 recorder가 맺게
    await flush(null);
    return queue.length === 0 && !view.composing && !view.compositionStarted;
  },
  paint(key, draw) {
    waiting.set(key, draw);
    paintWaiting();
  },
  show: (side) => columns.show(side),
  notice,
};
const columns = createColumns(desk);
const blocks = createBlocks(desk);
const review = createReview(desk);
const reading = createReading(desk);
const suggest = createSuggest(desk);
const chat = createChat(desk, () => (writer?.isOpen() ? writer.marks() : null));

/** AI 쓰기 칸. 편집기를 만든 뒤에 만든다 */
let writer: ReturnType<typeof createWriter> | null = null;

const view = new EditorView({
  parent: $("editor"),
  state: newState(""),
});

function newState(doc: string): EditorState {
  return EditorState.create({
    doc,
    extensions: [
      history(),
      keymap.of([
        { key: "Mod-s", preventDefault: true, run: () => (void save(), true) },
        { key: "Mod-o", preventDefault: true, run: () => (void openPicked(), true) },
        // 빈 줄에서 Space: 여기에 쓰는 칸을 연다(칸이 빈 채로 Space를 또 누르면 공백이 들어간다)
        {
          key: "Space",
          run: (v) => {
            const r = v.state.selection.main;
            if (!opened || !r.empty || !writer || v.composing) return false;
            if (v.state.doc.lineAt(r.head).length !== 0) return false;
            writer.open("write", r.head, null, "space");
            return true;
          },
        },
        // Mod-J: 선택이 있으면 고치고, 없으면 커서 자리에 쓴다
        {
          key: "Mod-j",
          preventDefault: true,
          run: (v) => {
            if (!opened || !writer) return false;
            const r = v.state.selection.main;
            if (r.empty) writer.open("write", r.head, null);
            else writer.open("edit", r.from, [r.from, r.to]);
            return true;
          },
        },
        // 글을 선택하고 /: 그 글을 고치는 칸을 연다(선택이 없으면 그냥 / 글자)
        {
          key: "/",
          run: (v) => {
            const r = v.state.selection.main;
            if (!opened || r.empty || !writer) return false;
            writer.open("edit", r.from, [r.from, r.to]);
            return true;
          },
        },
        ...defaultKeymap,
        ...historyKeymap,
      ]),
      EditorView.lineWrapping,
      cardDrop(blocks.chooseCardKind),
      contextMarks,
      blocks.extension,
      review.extension(),
      EditorView.contentAttributes.of({ spellcheck: "false", lang: "ko" }),
      placeholder("여기에 씁니다. 문장은 당신이 씁니다."),
      EditorState.readOnly.of(!opened),
      recorder((edits) => {
        queue.push(...edits);
        lastInput = Date.now();
        if (edits.some((e) => e.make === undefined)) lastTyped = lastInput;
        idleSent = false;
        setDirty(true);
      }),
      EditorView.updateListener.of((u) => {
        if (u.docChanged || u.selectionSet) moved = true;
        if (u.docChanged || u.selectionSet) blankPicked = u.transactions.some((tr) => tr.isUserEvent("input.ai"));
        if (u.focusChanged && !view.hasFocus) {
          lastTyped = 0;
          setTimeout(paintWaiting); // 다 쓰고 옆 칸으로 갔다: 기다리던 것을 그린다
        }
        if (u.docChanged) writer?.map(u.changes);
        else if (u.geometryChanged || u.viewportChanged) writer?.place();
        if (u.selectionSet || u.docChanged || u.focusChanged || u.geometryChanged) placeAskButton();
      }),
    ],
  });
}

/** 글을 선택하면 선택 위에 "AI" 버튼을 띄운다. 누르면 그 글을 고치는 칸이 열린다 */
function placeAskButton() {
  const btn = $("ask-ai");
  const r = view.state.selection.main;
  const show = opened && !r.empty && !blankPicked && view.hasFocus && !writer?.isOpen();
  const c = show ? view.coordsAtPos(r.from) : null;
  btn.hidden = !c;
  if (!c) return;
  btn.style.top = `${Math.round(Math.max(4, c.top - 30))}px`;
  btn.style.left = `${Math.round(c.left)}px`;
}

/** 알림이 적어도 이만큼은 보인다 */
const NOTICE_MS = 5000;
let noticedAt = 0;
/** 지금 알림이 기록 실패인가. 다시 되면 바로 지운다 */
let recordFailed = false;
/** 그사이 기록이 지나갔다. 시간이 되면 지운다 */
let noticeStale = false;

async function flush(idleAt: number | null) {
  if (!opened || (queue.length === 0 && idleAt === null)) return;
  const batch = queue;
  const path = docPath;
  queue = [];
  try {
    const st = await backend.recordEdits(batch, idleAt !== null, path);
    if (path === docPath && st.out_of_sync) await backend.resync(view.state.doc.toString(), path);
    if (path !== docPath) return; // 그사이 다른 글을 열었다
    if (st.now) renderNow($("now"), st.now);
    if (st.cards) renderCards($("cards"), st.cards);
    if (st.predictions) renderPredictions($("predictions"), $("predict-status"), st.predictions);
    if (idleAt !== null) blocks.settle();
    if (st.review) review.show(st.review);
    // 읽힌 뒤로 글이 바뀌었는지, 주장 자리가 그대로인지 멈출 때 다시 본다(모델 호출 없음)
    if (idleAt !== null && !reading.busy()) void reading.refresh();
    if (idleAt !== null) void suggest.refresh();
    const late = idleAt !== null ? takeNotice() : "";
    // 기록은 1초마다 돈다. 방금 뜬 다른 알림을 읽기 전에 지우지 않는다
    if (late || recordFailed || Date.now() - noticedAt >= NOTICE_MS) notice(late);
    else noticeStale = true;
    recordFailed = false;
  } catch (e) {
    if (path !== docPath) return;
    queue = batch.concat(queue); // 다음에 다시 보낸다
    notice(`기록 실패: ${e}`);
    recordFailed = true;
  }
}

setInterval(() => {
  if (opening) return;
  const now = Date.now();
  if (noticeStale && now - noticedAt >= NOTICE_MS) notice("");
  paintWaiting();
  if (!idleSent && now - lastInput >= IDLE_MS) {
    idleSent = true;
    void flush(now).then(autosave);
  } else if (queue.length > 0) {
    void flush(null);
  }
}, FLUSH_MS);

/** 서재 폴더. 열기 대화상자를 서재의 글/에서 연다 */
let library: string | null = null;

async function openPicked() {
  const path = await backend.pickDoc(library ? `${library}/글` : null);
  if (path) await openPath(path);
}

async function openPath(path: string) {
  if (dirty && !confirm("저장하지 않은 내용이 있습니다. 그래도 열까요?")) return;
  if (opening) return;
  opening = true;
  shield();
  try {
    await flush(null);
    const doc = await backend.openDoc(path);
    convert.close(); // 앞 글의 변환 화면
    writer?.close();
    opened = true;
    openSeq += 1;
    docPath = doc.path;
    queue = [];
    waiting.clear(); // 앞 글의 답
    lastInput = lastTyped = 0;
    idleSent = true;
    view.setState(newState(doc.text));
    moved = false;
    blocks.load(doc.blocks);
    $("title").textContent = doc.path;
    setDirty(false);
    renderNow($("now"), doc.now);
    renderCards($("cards"), doc.cards);
    renderPredictions($("predictions"), $("predict-status"), doc.predictions);
    showPurpose(doc.purpose);
    $("purpose-edit").hidden = false;
    $("reading-section").hidden = false;
    suggest.clear();
    opening = false;
    shield();
    await reading.refresh();
    await suggest.refresh();
    chat.load(doc.chat);
    $("convert-open").hidden = false;
    await review.load(doc.review);
    notice("");
    view.focus();
  } catch (e) {
    notice(`열지 못했습니다: ${e}`);
  } finally {
    if (opening) {
      opening = false;
      shield();
      if (opened) view.focus();
    }
  }
}

function showPurpose(v: backend.PurposeView) {
  purpose = v;
  renderPurpose($("purpose"), v);
}

function editPurpose() {
  if (!purpose) return;
  const back = () => {
    showPurpose(purpose!);
    view.focus();
  };
  $("purpose").replaceChildren(
    purposeForm(
      purpose,
      async (kind, fields) => {
        try {
          const saved = await backend.savePurpose(kind, fields);
          purpose = saved.purpose;
          if (saved.status.now) renderNow($("now"), saved.status.now);
          back();
          void reading.refresh(); // 목적 칸이 바뀌었다
          void suggest.refresh(); // 목적이 생겼으면 이제 추천할 수 있다
        } catch (e) {
          notice(`목적을 저장하지 못했습니다: ${e}`);
        }
      },
      back,
    ),
  );
  ($("purpose").querySelector("textarea") as HTMLTextAreaElement | null)?.focus();
}

/** 저장했으면(또는 열린 글이 없으면) true.
 * 저장하는 사이에 더 쓴 글이 있으면 "고침"을 그대로 둔다(다음 저장에 들어간다) */
async function save(): Promise<boolean> {
  if (!opened) return true;
  const seq = openSeq;
  await flush(null);
  if (seq !== openSeq) return false; // 그사이 다른 글을 열었다
  const doc = view.state.doc;
  try {
    await backend.saveDoc(doc.toString(), docPath);
    if (seq === openSeq && view.state.doc === doc) setDirty(false);
    return true;
  } catch (e) {
    if (seq !== openSeq) return false;
    notice(`저장하지 못했습니다: ${e}`);
    return false;
  }
}

/** 입력이 멈추면 자동으로 저장한다. 앱이 갑자기 꺼져도 멈춘 때까지 쓴 글은 파일에 남는다.
 * 한글을 조합하는 중이면(글자가 아직 확정되지 않음) 이번에는 건너뛴다 */
async function autosave() {
  if (!opened || opening || !dirty || view.composing) return;
  await save();
}

/** 창을 닫거나 앱을 끄기 전: 쓴 것을 기록하고, 고친 글이면 묻지 않고 저장한다.
 * 저장하지 못했을 때만 묻는다(저장하지 않고 닫을지). 써줘 미리보기는 본문이 아니므로 버린다 */
async function beforeClose() {
  await backend.closeAck().catch(() => undefined);
  await convert.keep();
  await flush(null);
  let saved = true;
  while (dirty && saved) saved = await save(); // 저장하는 사이에 더 친 글도 저장한다
  if (saved || confirm("글을 저장하지 못했습니다. 저장하지 않고 닫을까요?")) await backend.closeNow();
  else await backend.closeCancel().catch(() => undefined);
}

function setDirty(d: boolean) {
  dirty = d;
  $("saved").textContent = opened ? (d ? "고침" : "저장됨") : "";
}

function notice(s: string) {
  noticedAt = s ? Date.now() : 0;
  noticeStale = false;
  $("notice").textContent = s;
}

void backend
  .onCollected(async (note) => {
    pendingNotice = note.error ?? "";
    if (!opened || !isIdle()) return; // 다음 멈춤에 record_edits가 카드를 함께 돌려준다
    try {
      renderCards($("cards"), await backend.listCards());
      renderPredictions($("predictions"), $("predict-status"), await backend.predictionsView());
    } catch {
      // 다음 멈춤에 다시 그린다
    }
    notice(takeNotice());
  })
  .catch(() => undefined);

void backend
  .onReviewed(async (note) => {
    if (note.error) pendingNotice = note.error;
    if (!opened || !review.on() || !isIdle()) return; // 쓰는 중이면 다음 멈춤에 record_edits가 함께 돌려준다
    try {
      review.show(await backend.reviewView());
    } catch {
      // 다음 멈춤에 다시 그린다
    }
    notice(takeNotice());
  })
  .catch(() => undefined);

void backend
  .onSuggested(async (note) => {
    if (note.error) pendingNotice = note.error;
    if (!opened || !isIdle()) return; // 다음 멈춤에 그린다
    await suggest.refresh();
    notice(takeNotice());
  })
  .catch(() => undefined);

writer = createWriter($("write"), {
  view,
  flush: () => flush(null),
  notice,
  marksChanged: () => {
    chat.markContext();
    placeAskButton();
  },
  makeBlock: (kind, instruction, at, exclude) => void blocks.make(kind, instruction, at, exclude),
  cardsChanged: () => {
    backend
      .listCards()
      .then((c) => renderCards($("cards"), c))
      .catch(() => undefined);
  },
});
// 버튼을 눌러도 본문 선택과 초점이 그대로 있게 한다
$("ask-ai").addEventListener("mousedown", (e) => e.preventDefault());
$("ask-ai").addEventListener("click", () => {
  const r = view.state.selection.main;
  if (!opened || r.empty || !writer) return;
  writer.open("edit", r.from, [r.from, r.to], "button");
});
view.scrollDOM.addEventListener("scroll", () => writer?.place());
window.addEventListener("resize", () => writer?.place());

$("open").addEventListener("click", () => void openPicked());
$("purpose-edit").addEventListener("click", editPurpose);
void backend.onCloseRequested(() => void beforeClose()).catch(() => undefined);
window.addEventListener("beforeunload", (e) => {
  if (dirty) e.preventDefault();
});

createLibrary($("library"), desk);

/** 덮는 화면이 열려 있거나 글을 여는 동안 뒤의 화면에 글쇠와 초점이 가지 않게 막는다 */
function shield() {
  const over = ["setup", "sources", "convert"].some((id) => !$(id).hidden);
  for (const e of document.querySelectorAll<HTMLElement>("header, main, #write, #ask-ai")) e.inert = over || opening;
}
const covers = new MutationObserver(shield);
for (const id of ["setup", "sources", "convert"]) covers.observe($(id), { attributes: true, attributeFilter: ["hidden"] });

const setup = createSetup($("setup"), {
  openPath,
  closed: () => {
    blocks.forgetModels(); // 키나 모델을 바꿨을 수 있다
    shield();
    if (opened) view.focus();
  },
});

const convert = createConvert($("convert"), {
  // 쓴 것까지 앱에 보낸 뒤 바꾼다
  sync: async () => {
    await flush(null);
    if (queue.length) throw new Error("방금 쓴 글을 앱에 보내지 못했습니다");
  },
  charts: blocks.charts,
  path: () => docPath,
  closed: () => {
    shield();
    $("convert-open").focus();
  },
});
$("convert-open").addEventListener("click", () => void convert.show());
const sources = createSources($("sources"), () => {
  shield();
  $("sources-open").focus();
});
$("sources-open").addEventListener("click", () => void sources.show());
$("settings").addEventListener("click", () => void showSetup());
async function showSetup() {
  try {
    library = (await setup.show()).library;
  } catch (e) {
    notice(`설정을 읽지 못했습니다: ${e}`);
  }
}

// 새 글: 막대 안의 작은 칸에 제목을 적는다
const newForm = $("new-form") as HTMLFormElement;
const newTitle = $("new-title") as HTMLInputElement;
$("new").addEventListener("click", () => {
  if (!library) return void showSetup();
  newForm.hidden = !newForm.hidden;
  if (!newForm.hidden) newTitle.focus();
});
newForm.addEventListener("submit", async (e) => {
  e.preventDefault();
  try {
    const path = await backend.newDoc(newTitle.value);
    newTitle.value = "";
    newForm.hidden = true;
    await openPath(path);
  } catch (err) {
    notice(String(err));
  }
});
newTitle.addEventListener("keydown", (e) => {
  if (e.key === "Escape") newForm.hidden = true;
});

// 서재를 아직 고르지 않았으면 첫 실행 화면. 아니면 실행할 때 준 글, 없으면 서재에서 가장 최근 글을 연다
void (async () => {
  // 쓰는 화면의 글씨(설정 [editor]). 못 읽으면 기본값 그대로
  applyEditor(await backend.editorSettings().catch(() => null));
  try {
    const v = await backend.setupView();
    library = v.library;
    if (v.first_run) return void (await setup.show());
  } catch {
    // 설정을 못 읽어도 글은 열 수 있다
  }
  const p = await backend.initialPath().catch(() => null);
  if (p) await openPath(p);
})();

// 시험에서 화면을 다루려고 연다(배포판에서도 해가 없다: 같은 창 안의 함수일 뿐이다)
Object.assign(window, { yeobaek: { view, openPath, save, flush, writer, setup } });
