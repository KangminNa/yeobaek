// 여백 화면: 가운데 편집기, 옆 패널.
// 편집은 모아서 1초마다 앱에 보낸다. 4초 동안 입력이 없으면 "멈춤"을 알리고(지우던 구간이 닫힌다), 고친 글이면 저장한다.
// 패널은 타이핑 중에 바꾸지 않는다. 그리는 때는 셋뿐이다: 글을 열 때, 입력이 멈췄을 때, 목적을 저장할 때.
// 자동 수집은 뒤에서 끝난다. 끝났을 때 입력이 멈춰 있으면 "모은 것"만 다시 그리고, 쓰는 중이면 다음 멈춤에 그린다.
// 새 카드를 알리는 소리, 깜빡임, 숫자 표시는 없다.
// 대화: 칸 아래에 이번 물음에 함께 갈 맥락을 보여주고(보이는 것이 맥락이다), 눌러서 뺄 수 있다.
// 칸에 있는 동안 본문에 들어갈 문단을 옅게 표시한다.
// AI 쓰기(write.ts): 빈 줄에서 Space, Mod-J, 글을 선택하면 뜨는 "AI" 버튼(또는 선택하고 `/`)으로 부른다.
// 칸이 열려 있는 동안은 그 칸의 맥락 문단을 표시한다.
// 검토 보기(켰을 때만): 앱이 멈출 때 주장을 검토하고, 반박 있는 주장(●)과 견딘 주장(○)을 여백에 점으로, 패널 "반박"에 글로 보인다.
// 켜고 끈 것은 이 컴퓨터(localStorage)에 남아 다음에 열 때도 그대로다.
// 블록(block-mark.ts): 쓰는 칸의 /도표 /표 /인용으로 그 자리에 자리 줄을 넣고, 만드는 동안 계속 쓴다.
// 블록을 누르면 패널 "블록"에서 말로 고치고(새 버전), 이전 버전으로 돌아가고, 캡션을 쓴다.

import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap, placeholder } from "@codemirror/view";

import * as backend from "./backend";
import { type BlockUI, blockMarks, findMarkers, marker, setBlocks } from "./block-mark";
import { contextMarks, setContextMarks } from "./context-mark";
import type { Edit } from "./input";
import {
  purposeForm,
  renderBlock,
  renderCards,
  renderPredictions,
  renderContext,
  renderNow,
  renderPrevious,
  renderPurpose,
  renderReview,
  renderTurns,
} from "./panel";
import { renderReading } from "./reading";
import { renderSuggest } from "./suggest";
import { claimMarks, setClaimMarks } from "./review-mark";
import { CARD_MIME, cardDrop, closeKindMenu, type DraggedCard, encodeCard, kindsFor, openKindMenu } from "./card-drop";
import { applyEditor } from "./editor-style";
import { createLibrary } from "./library";
import { recorder } from "./recorder";
import { createSetup } from "./setup";
import { createConvert } from "./convert";
import { createSources } from "./sources";
import { createWriter } from "./write";

const FLUSH_MS = 1_000;
const IDLE_MS = 4_000;

const $ = (id: string) => document.getElementById(id)!;

let queue: Edit[] = [];
let lastInput = 0;
let idleSent = true;
let dirty = false;
let opened = false;
/** 편집기에 보이는 글 */
let docPath = "";
/** 다른 글을 여는 중. 그동안 쓴 글은 어느 쪽에도 남지 않으므로 받지 않는다 */
let opening = false;
let purpose: backend.PurposeView | null = null;
/** 대화 */
let turns: backend.Turn[] = [];
let contextItems: backend.ContextItem[] = [];
/** 이번 물음에서 뺀 맥락 항목. 보내고 나면 비운다 */
let excluded = new Set<string>();
let asking = false;
/** 칸(물음 칸과 칩)에 있다. 칩을 누르면 브라우저마다 초점이 달라서(WebKit은 버튼에 초점을 주지 않는다) 따로 센다 */
let inBox = false;
/** 글을 열 때마다 는다. 묻는 사이 다른 글을 열었으면 온 답을 그리지 않는다 */
let openSeq = 0;
/** 쓰는 중에 온 알림. 다음 멈춤에 보인다 */
let pendingNotice = "";

/** 알림은 한 번만 보인다 */
function takeNotice(): string {
  const s = pendingNotice;
  pendingNotice = "";
  return s;
}

const isIdle = () => queue.length === 0 && Date.now() - lastInput >= IDLE_MS;

/** 검토 보기를 켰다. 이 컴퓨터에 남긴다 */
const REVIEW_KEY = "yeobaek.review";
let reviewing = localStorage.getItem(REVIEW_KEY) === "1";
const claims = claimMarks((hash) => pickClaim(hash));

/** 이 글의 블록(앱이 준 것, 만드는 중인지). 편집기 상태에도 같은 것을 넣는다 */
let blockUI = new Map<number, BlockUI>();
/** 패널에 연 블록 */
let picked: number | null = null;
/** 쓰는 중에 바뀐 블록. 패널은 다음 멈춤에 그린다(본문의 블록은 바로 채운다) */
let blockStale = false;
/** 블록마다 고른 모델(""이면 역할의 모델). 이 창에서만 기억한다 */
let blockModels = new Map<number, string>();
/** 블록을 처음 만들 때 칸 아래에서 뺀 항목. 패널에서 고치거나 비교할 때도 그대로 뺀다(패널에는 칩이 없다) */
let blockExclude = new Map<number, string[]>();
/** 블록 칸에서 고를 모델(글 모델, 그림 모델). 처음 블록을 열 때 받는다 */
let modelLists: { text: backend.Choice[]; images: backend.Choice[] } | null = null;
let modelListsLoading = false;
const blocks = blockMarks((id) => pickBlock(id));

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
      cardDrop((card, pos, x, y) => chooseCardKind(card, pos, x, y)),
      contextMarks,
      blocks,
      claims.extension(reviewing),
      EditorView.contentAttributes.of({ spellcheck: "false", lang: "ko" }),
      placeholder("여기에 씁니다. 문장은 당신이 씁니다."),
      EditorState.readOnly.of(!opened),
      recorder((edits) => {
        queue.push(...edits);
        lastInput = Date.now();
        idleSent = false;
        setDirty(true);
      }),
      EditorView.updateListener.of((u) => {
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
  const show = opened && !r.empty && view.hasFocus && !writer?.isOpen();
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
    if (idleAt !== null && blockStale && picked !== null) {
      blockStale = false;
      showBlock(picked);
    }
    if (st.review) showReview(st.review);
    // 읽힌 뒤로 글이 바뀌었는지, 주장 자리가 그대로인지 멈출 때 다시 본다(모델 호출 없음)
    if (idleAt !== null && !readingBusy) void refreshReading();
    if (idleAt !== null) void refreshSuggest();
    const waiting = idleAt !== null ? takeNotice() : "";
    // 기록은 1초마다 돈다. 방금 뜬 다른 알림을 읽기 전에 지우지 않는다
    if (waiting || recordFailed || Date.now() - noticedAt >= NOTICE_MS) notice(waiting);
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
    closeKindMenu();
    view.setState(newState(doc.text));
    picked = null;
    $("block-section").hidden = true;
    blockUI = new Map(doc.blocks.map((b) => [b.id, { view: b, making: false, note: null }]));
    blockModels = new Map();
    blockExclude = new Map();
    view.dispatch({ effects: setBlocks.of({ reset: true, blocks: [...blockUI] }) });
    $("title").textContent = doc.path;
    setDirty(false);
    renderNow($("now"), doc.now);
    renderCards($("cards"), doc.cards);
    renderPredictions($("predictions"), $("predict-status"), doc.predictions);
    showPurpose(doc.purpose);
    $("purpose-edit").hidden = false;
    $("reading-section").hidden = false;
    $("suggest-section").hidden = false;
    opening = false;
    shield();
    await refreshReading();
    await refreshSuggest();
    asking = false;
    turns = doc.chat.turns;
    excluded = new Set();
    showChat(doc.chat.context);
    renderPrevious($("previous-section"), $("previous"), doc.chat.previous);
    $("ask").hidden = false;
    $("review-toggle").hidden = false;
    $("convert-open").hidden = false;
    // 앱을 새로 켰으면 앱은 아직 검토 보기를 모른다. 이 컴퓨터에 남긴 대로 맞춘다
    showReview(doc.review.on === reviewing ? doc.review : await backend.setReview(reviewing));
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
          void refreshReading(); // 목적 칸이 바뀌었다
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
  const saved = !dirty || (await save());
  if (saved || confirm("글을 저장하지 못했습니다. 저장하지 않고 닫을까요?")) await backend.closeNow();
  else await backend.closeCancel().catch(() => undefined);
}

const questionBox = () => $("question") as HTMLTextAreaElement;
const cursor = () => (opened ? view.state.selection.main.head : null);

function showChat(context: backend.ContextItem[]) {
  contextItems = context;
  renderTurns($("turns"), turns);
  drawContext();
  questionBox().disabled = asking;
}

function drawContext() {
  renderContext($("context"), contextItems, excluded, (key) => {
    if (excluded.has(key)) excluded.delete(key);
    else excluded.add(key);
    drawContext();
  });
  markContext();
}

/** 칸에 있거나 답을 기다리는 동안만 본문에 맥락 문단을 표시한다. AI 쓰기 칸이 열려 있으면 그 칸의 것 */
function markContext() {
  let ranges: [number, number][] = [];
  if (opened && writer?.isOpen()) ranges = writer.marks();
  else if (opened && (asking || inBox))
    ranges = contextItems.filter((c) => !excluded.has(c.key)).flatMap((c) => c.ranges ?? []);
  view.dispatch({ effects: setContextMarks.of(ranges) });
}

/** 칸에 들어오면 지금 글 기준으로 맥락을 다시 받는다 */
async function refreshContext() {
  if (!opened || asking) return;
  const seq = openSeq;
  await flush(null);
  try {
    const v = await backend.chatView(cursor());
    if (seq === openSeq && !asking) showChat(v.context);
  } catch (e) {
    notice(`맥락을 읽지 못했습니다: ${e}`);
  }
}

async function sendQuestion() {
  const box = questionBox();
  const question = box.value.trim();
  if (!opened || asking || !question) return;
  const seq = openSeq;
  asking = true;
  box.disabled = true;
  // 답을 기다리는 동안 물음과 "…"을 보여준다
  const waiting: backend.Turn = {
    id: -1, at: Date.now(), question, items: [], blocked: 0, error: null, model: null, pending: true,
  };
  renderTurns($("turns"), [...turns, waiting]);
  await flush(null); // 물음에 앞서 쓴 것까지 맥락에 들어가게
  let turn: backend.Turn;
  let ok = false;
  try {
    turn = await backend.ask(question, cursor(), [...excluded]);
    ok = true;
  } catch (e) {
    turn = { ...waiting, pending: false, error: String(e) };
  }
  if (seq !== openSeq) return; // 그사이 다른 글을 열었다
  asking = false;
  turns = [...turns, turn];
  if (ok) {
    box.value = "";
    excluded = new Set();
  }
  showChat(contextItems);
  void refreshContext();
  if (canFocus()) box.focus();
}

// 글만 읽으면(11-2)
let readingBusy = false;

function showReading(v: backend.ReadingView) {
  const go = $("reading-go") as HTMLButtonElement;
  renderReading($("reading"), $("reading-status"), go, v, {
    jump: ([from, to]) => {
      const end = view.state.doc.length;
      view.dispatch({ selection: { anchor: Math.min(from, end), head: Math.min(to, end) }, scrollIntoView: true });
      view.focus();
    },
  });
  if (readingBusy) {
    go.disabled = true;
    go.textContent = "읽는 중…";
  }
}

async function refreshReading() {
  if (!opened) return;
  const seq = openSeq;
  try {
    const v = await backend.readingView();
    if (seq === openSeq) showReading(v);
  } catch {
    // 다음 멈춤에 다시 그린다
  }
}

async function readDraft() {
  if (!opened || readingBusy) return;
  const seq = openSeq;
  readingBusy = true;
  const go = $("reading-go") as HTMLButtonElement;
  go.disabled = true;
  go.textContent = "읽는 중…";
  $("reading-status").textContent = "본문만 보냅니다. 목적, 제목, 대화, 모은 자료는 보내지 않습니다.";
  try {
    await flush(null); // 읽힐 본문을 앱과 맞춘다
    const v = await backend.readDraft();
    readingBusy = false;
    if (seq === openSeq) showReading(v);
    else await refreshReading(); // 새 글의 단추를 풀어 준다
  } catch (e) {
    readingBusy = false;
    if (seq === openSeq) notice(`읽히지 못했습니다: ${e}`);
    await refreshReading();
  }
}

$("reading-go").addEventListener("click", () => void readDraft());

// 다음에 쓸 것(쓸거리 추천)
/** 멈추면 저절로 추천. 이 컴퓨터에 남긴다. 끄지 않았으면 켜져 있다 */
const SUGGEST_KEY = "yeobaek.suggest";
const suggestAuto = $("suggest-auto") as HTMLInputElement;
suggestAuto.checked = localStorage.getItem(SUGGEST_KEY) !== "0";
let suggestBusy = false;

async function sendSuggesting() {
  try {
    await backend.setSuggesting(suggestAuto.checked);
  } catch (e) {
    notice(`저절로 추천을 바꾸지 못했습니다: ${e}`);
  }
}
suggestAuto.addEventListener("change", () => {
  localStorage.setItem(SUGGEST_KEY, suggestAuto.checked ? "1" : "0");
  void sendSuggesting();
});
void sendSuggesting(); // 앱은 화면이 알려 줄 때까지 저절로 추천하지 않는다

function showSuggest(v: backend.SuggestView) {
  const go = $("suggest-go") as HTMLButtonElement;
  renderSuggest($("suggest"), $("suggest-status"), go, v, {
    jump: ([from, to]) => {
      const end = view.state.doc.length;
      view.dispatch({ selection: { anchor: Math.min(from, end), head: Math.min(to, end) }, scrollIntoView: true });
      view.focus();
    },
    dismiss: (event, index) => {
      const seq = openSeq;
      backend
        .dismissSuggestion(event, index)
        .then((next) => seq === openSeq && showSuggest(next))
        .catch((e) => notice(`치우지 못했습니다: ${e}`));
    },
  });
  if (suggestBusy) {
    go.disabled = true;
    go.textContent = "고르는 중…";
  }
}

async function refreshSuggest() {
  if (!opened) return;
  const seq = openSeq;
  try {
    const v = await backend.suggestView();
    if (seq === openSeq && v) showSuggest(v);
  } catch {
    // 다음 멈춤에 다시 그린다
  }
}

$("suggest-go").addEventListener("click", async () => {
  if (!opened || suggestBusy) return;
  const seq = openSeq;
  suggestBusy = true;
  const go = $("suggest-go") as HTMLButtonElement;
  go.disabled = true;
  go.textContent = "고르는 중…";
  $("suggest-status").textContent = "목적, 본문, 모은 자료, 서재에서 찾은 조각을 대화 모델에 보냅니다.";
  try {
    await flush(null);
    const v = await backend.suggestNow();
    suggestBusy = false;
    if (seq === openSeq) showSuggest(v);
  } catch (e) {
    suggestBusy = false;
    if (seq === openSeq) notice(`추천받지 못했습니다: ${e}`);
  }
  if (seq !== openSeq) await refreshSuggest();
  else if ($("suggest-go").textContent === "고르는 중…") await refreshSuggest();
});

/** 검토 보기를 그린다: 패널 "반박"과 여백의 점. 끄면 둘 다 지운다 */
function showReview(v: backend.ReviewView) {
  $("review-section").hidden = !v.on;
  $("review-toggle").setAttribute("aria-pressed", String(v.on));
  if (v.on) renderReview($("claims"), $("review-status"), v);
  view.dispatch({ effects: setClaimMarks.of(v.on ? v.claims.map((c) => ({ hash: c.hash, range: c.range, holds: c.holds })) : []) });
}

async function toggleReview() {
  if (!opened) return;
  reviewing = !reviewing;
  localStorage.setItem(REVIEW_KEY, reviewing ? "1" : "0");
  claims.toggle(view, reviewing);
  try {
    await flush(null); // 쓴 것까지 보고 고르게
    showReview(await backend.setReview(reviewing));
  } catch (e) {
    notice(`검토 보기를 바꾸지 못했습니다: ${e}`);
  }
}

function setBlock(id: number, ui: BlockUI) {
  blockUI.set(id, ui);
  view.dispatch({ effects: setBlocks.of({ blocks: [[id, ui]] }) });
  if (picked !== id) return;
  // 패널을 보고 있거나 멈춰 있으면 바로, 쓰는 중이면 다음 멈춤에
  if (isIdle() || $("block-section").contains(document.activeElement)) showBlock(id);
  else blockStale = true;
}

/** 블록 자리 줄의 위치(맥락의 "쓰는 곳"). 지웠으면 null */
function blockPos(id: number): number | null {
  return findMarkers(view.state.doc).find(([, , b]) => b === id)?.[0] ?? null;
}

/** 쓰는 칸의 /도표 등: 그 자리에 자리 줄을 넣고, 뒤에서 만든다(계속 쓸 수 있다) */
async function makeBlock(kind: backend.BlockKind, instruction: string, at: number, exclude: string[]) {
  const id = await placeBlock(kind, at);
  if (id === null) return;
  blockExclude.set(id, exclude);
  await runBlock(id, instruction, exclude);
}

/** 블록을 하나 만들고 그 자리 줄을 본문에 넣는다. 만들지 못했으면 null */
async function placeBlock(kind: backend.BlockKind, at: number): Promise<number | null> {
  if (!opened) return null;
  const seq = openSeq;
  let id: number;
  try {
    id = await backend.newBlock(kind);
  } catch (e) {
    notice(`블록을 만들지 못했습니다: ${e}`);
    return null;
  }
  if (seq !== openSeq) return null;
  // 자리 줄은 한 줄을 다 쓴다: 빈 줄이면 그 줄에, 글이 있는 줄이면 그 줄 뒤에
  const doc = view.state.doc;
  const line = doc.lineAt(Math.min(at, doc.length));
  const from = line.length === 0 ? line.from : line.to;
  let insert = (line.length === 0 ? "" : "\n") + marker(id);
  const next = view.state.sliceDoc(from, from + 1);
  insert += next === "\n" ? "" : "\n";
  blockUI.set(id, { view: null, making: true, note: null });
  view.dispatch({
    changes: { from, insert },
    selection: { anchor: from + insert.length },
    userEvent: "input.block",
    effects: setBlocks.of({ blocks: [[id, blockUI.get(id)!]] }),
  });
  view.focus();
  return id;
}

/** 놓은 카드로 무엇을 만들지 고른다. 인용밖에 안 되면 바로 만든다 */
function chooseCardKind(card: DraggedCard, pos: number, x: number, y: number) {
  if (!opened) return;
  const kinds = kindsFor(card.numbers);
  if (kinds.length === 1) return void dropCard(card.id, kinds[0], pos);
  openKindMenu(x, y, kinds, (k) => void dropCard(card.id, k, pos));
}

// 카드 끌기: 패널이 다시 그려져도 되게 위임으로 받는다
$("panel").addEventListener("dragstart", (e) => {
  const li = (e.target as HTMLElement).closest?.(".card[data-card]") as HTMLElement | null;
  if (!li || !e.dataTransfer) return;
  e.dataTransfer.setData(CARD_MIME, encodeCard({ id: li.dataset.card!, numbers: li.dataset.numbers === "true" }));
  e.dataTransfer.effectAllowed = "copy";
});
// 끌지 않고: 커서가 있는 문단 뒤에
$("panel").addEventListener("click", (e) => {
  const btn = (e.target as HTMLElement).closest?.(".card-insert");
  const li = btn?.closest(".card[data-card]") as HTMLElement | null;
  if (!btn || !li || !opened) return;
  const pos = view.state.selection.main.head;
  const c = view.coordsAtPos(pos);
  const r = btn.getBoundingClientRect();
  chooseCardKind({ id: li.dataset.card!, numbers: li.dataset.numbers === "true" }, pos, c?.left ?? r.left, c?.bottom ?? r.bottom);
});

/** 카드를 끌어다 놓았다(11-3): 그 자리에 블록을 만들고 카드의 원문 구절로 채운다 */
async function dropCard(card: string, kind: backend.BlockKind, at: number) {
  const id = await placeBlock(kind, at);
  if (id === null) return;
  await runWith(id, () => backend.cardBlock(id, card));
}

/** 만들거나 고친다. 쓰는 동안 돈다. 답이 오면 그 블록만 다시 그린다.
 * 블록에 고른 모델이 있으면 그 모델로, `compare`면 지금 버전을 두고 비교 후보를 만든다 */
async function runBlock(id: number, instruction: string, exclude: string[], compare = false) {
  await runWith(id, () => backend.makeBlock(id, instruction, blockPos(id), exclude, blockModels.get(id) || null, compare));
}

/** 블록을 만드는 호출 하나를 돌리고 그 블록만 다시 그린다 */
async function runWith(id: number, call: () => Promise<backend.BlockView>) {
  const seq = openSeq;
  const path = $("title").textContent;
  const before = blockUI.get(id);
  setBlock(id, { view: before?.view ?? null, making: true, note: null });
  await flush(null); // 자리 줄과 쓴 것까지 앱이 보게
  // 그사이 같은 글을 다시 열었으면 답은 그 글에 기록됐다: 앱에서 다시 읽는다
  const reread = () => {
    if ($("title").textContent !== path) return;
    const s = openSeq;
    void backend
      .blockView(id)
      .then((v) => s === openSeq && setBlock(id, { view: v, making: false, note: null }))
      .catch(() => {});
  };
  try {
    const v = await call();
    if (seq !== openSeq) return reread();
    setBlock(id, { view: v, making: false, note: v.declined });
  } catch (e) {
    if (seq !== openSeq) return reread();
    // 기다리는 동안 캡션 등을 바꿨을 수 있다: 요청 전 모습이 아니라 지금 모습(앱에서 읽은 것)으로
    const note = String(e);
    setBlock(id, { view: blockUI.get(id)?.view ?? before?.view ?? null, making: false, note });
    void backend
      .blockView(id)
      .then((v) => seq === openSeq && setBlock(id, { view: v, making: false, note }))
      .catch(() => {});
  }
}

/** 블록 칸의 모델 목록을 한 번 받는다(회사에 물으므로 늦게 온다) */
function loadModelLists() {
  if (modelLists || modelListsLoading) return;
  modelListsLoading = true;
  backend
    .modelChoices()
    .then((r) => {
      modelLists = { text: r.choices ?? [], images: r.images ?? [] };
      if (picked !== null) showBlock(picked);
    })
    .catch(() => {})
    .finally(() => (modelListsLoading = false));
}

/** 블록을 누르면 패널에 그 블록을 연다 */
function pickBlock(id: number) {
  loadModelLists();
  picked = id;
  $("block-section").hidden = false;
  showBlock(id);
  $("block-section").scrollIntoView({ block: "nearest" });
  const seq = openSeq;
  if (!blockUI.get(id)?.view)
    backend
      .blockView(id)
      .then((v) => {
        if (seq !== openSeq) return; // 그사이 다른 글을 열었다
        setBlock(id, { view: v, making: blockUI.get(id)?.making ?? false, note: blockUI.get(id)?.note ?? null });
      })
      .catch((e) => notice(`블록을 읽지 못했습니다: ${e}`));
}

function showBlock(id: number) {
  blockStale = false;
  const ui = blockUI.get(id);
  if (!ui?.view) {
    $("block").replaceChildren();
    return;
  }
  const v = ui.view;
  const choices = (v.kind === "photo" ? modelLists?.images : modelLists?.text) ?? [];
  renderBlock($("block"), ui.view, ui.making, ui.note, {
    version: (n) =>
      void backend
        .setBlockVersion(id, n)
        .then((v) => setBlock(id, { view: v, making: false, note: null }))
        .catch((e) => notice(`버전을 바꾸지 못했습니다: ${e}`)),
    caption: (text) =>
      void backend
        .setBlockCaption(id, text)
        .then((v) => setBlock(id, { ...blockUI.get(id)!, view: { ...v, declined: null, dropped: 0 } }))
        .catch((e) => notice(`캡션을 저장하지 못했습니다: ${e}`)),
    revise: (text) => void runBlock(id, text, blockExclude.get(id) ?? []),
    model: (m) => {
      blockModels.set(id, m);
      showBlock(id);
    },
    compare: () => {
      const req = v.versions.find((x) => x.version === v.version)?.request;
      if (req) void runBlock(id, req, blockExclude.get(id) ?? [], true);
    },
    dismiss: () => setBlock(id, { ...blockUI.get(id)!, view: { ...blockUI.get(id)!.view!, candidate: null } }),
    close: () => {
      picked = null;
      $("block-section").hidden = true;
      view.focus();
    },
  }, { choices, chosen: blockModels.get(id) ?? "" });
}

/** 여백의 점을 누르면 패널의 그 주장으로 간다 */
function pickClaim(hash: string) {
  const li = [...$("claims").querySelectorAll<HTMLElement>(".claim")].find((l) => l.dataset.hash === hash);
  if (!li) return;
  $("claims").querySelectorAll(".picked").forEach((l) => l.classList.remove("picked"));
  li.classList.add("picked");
  li.scrollIntoView({ block: "nearest" });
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
    if (!opened || !reviewing || !isIdle()) return; // 쓰는 중이면 다음 멈춤에 record_edits가 함께 돌려준다
    try {
      showReview(await backend.reviewView());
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
    await refreshSuggest();
    notice(takeNotice());
  })
  .catch(() => undefined);

writer = createWriter($("write"), {
  view,
  flush: () => flush(null),
  notice,
  marksChanged: () => {
    markContext();
    placeAskButton();
  },
  makeBlock: (kind, instruction, at, exclude) => void makeBlock(kind, instruction, at, exclude),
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
$("review-toggle").addEventListener("click", () => void toggleReview());
$("purpose-edit").addEventListener("click", editPurpose);
questionBox().addEventListener("focus", () => void refreshContext());
// 칸 아래 칩도 칸의 일부다. 칸 밖을 누르거나 초점이 칸 밖으로 가면 표시를 끈다
const leaveOrEnter = (e: Event) => {
  const now = e.target instanceof Node && $("ask").contains(e.target);
  if (now !== inBox) {
    inBox = now;
    markContext();
  }
};
document.addEventListener("mousedown", leaveOrEnter, true);
document.addEventListener("focusin", leaveOrEnter, true);
// 칩을 눌러도 물음 칸의 초점을 뺏지 않는다(쓰던 물음을 이어 쓴다)
$("context").addEventListener("mousedown", (e) => e.preventDefault());
questionBox().addEventListener("keydown", (e) => {
  // 한글 조합 중의 Enter는 글자를 확정하는 것이다(보내지 않는다)
  if (e.key !== "Enter" || e.shiftKey || e.isComposing || e.keyCode === 229) return;
  e.preventDefault();
  void sendQuestion();
});
$("ask").addEventListener("submit", (e) => {
  e.preventDefault();
  void sendQuestion();
});
void backend.onCloseRequested(() => void beforeClose()).catch(() => undefined);
window.addEventListener("beforeunload", (e) => {
  if (dirty) e.preventDefault();
});

createLibrary($("library"), { notice });

/** 덮는 화면이 열려 있거나 글을 여는 동안 뒤의 화면에 글쇠와 초점이 가지 않게 막는다 */
function shield() {
  const over = ["setup", "sources", "convert"].some((id) => !$(id).hidden);
  for (const e of document.querySelectorAll<HTMLElement>("header, main, #write, #ask-ai")) e.inert = over || opening;
}
const covers = new MutationObserver(shield);
for (const id of ["setup", "sources", "convert"]) covers.observe($(id), { attributes: true, attributeFilter: ["hidden"] });

/** 늦게 온 답이 다른 곳에서 쓰고 있는 초점을 뺏지 않게: 초점이 아무 데도 없을 때만 옮긴다 */
const canFocus = () => !document.activeElement || document.activeElement === document.body;

const setup = createSetup($("setup"), {
  openPath,
  closed: () => {
    modelLists = null; // 키나 모델을 바꿨을 수 있다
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
  charts: () =>
    findMarkers(view.state.doc)
      .map(([, , id]) => blockUI.get(id)?.view)
      .filter((v): v is backend.BlockView => !!v?.data && v.kind === "chart"),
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
