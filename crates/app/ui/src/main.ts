// 여백 화면: 왼쪽 반은 내가 쓰는 글, 오른쪽 반은 옆 칸(위에 같이 쓰기·대화·이 글 가운데 하나, 아래에 자료 한 줄). 여닫기는 columns.ts.
// 편집은 모아서 1초마다 앱에 보낸다. 4초 동안 입력이 없으면 "멈춤"을 알리고(지우던 구간이 닫힌다), 고친 글이면 저장한다.
// 옆 칸은 타이핑 중에 바꾸지 않는다. 그리는 때는 셋이다: 글을 열 때, 입력이 멈췄을 때, 사용자가 옆 칸에서 무엇을 눌렀을 때.
// 누른 것의 답이 쓰는 중에 오면 맡아 두었다가 멈추면 그린다(Desk.paint).
// 자동 수집은 뒤에서 끝난다. 끝났을 때 입력이 멈춰 있으면 "모은 것"만 다시 그리고, 쓰는 중이면 다음 멈춤에 그린다.
// 새 카드를 알리는 소리와 깜빡임은 없다. 자료 줄의 숫자만 바뀐다.
// AI 쓰기(write.ts): 빈 줄에서 Space, Mod-J, 글을 선택하면 뜨는 "AI" 버튼(또는 선택하고 `/`)으로 부른다.
// 칸이 열려 있는 동안은 그 칸의 맥락 문단을 표시한다.
// 기능마다 파일이 따로 있다: 추천 글 suggest.ts, 대화 chat.ts, 블록 blocks.ts, 검토 review.ts, 글만 읽기 reading.ts.
// 여기는 편집기, 열기, 기록, 저장, 닫기를 맡고, 그 기능들에게 desk.ts의 Desk를 빌려준다.

import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap, placeholder } from "@codemirror/view";

import * as backend from "./backend";
import { createBeside } from "./beside";
import { createBlocks } from "./blocks";
import { cardDrop } from "./card-drop";
import { createChat } from "./chat";
import { createCards } from "./cards";
import { putCite } from "./cite";
import { copy } from "./clipboard";
import { createColumns } from "./columns";
import { createDocs } from "./docs";
import { createLost } from "./lost";
import { contextMarks } from "./context-mark";
import { createConvert } from "./convert";
import { $, MOD, type Desk } from "./desk";
import { hold, reading as readingAt, same } from "./hold";
import { applyEditor } from "./editor-style";
import { finder, openFind } from "./find";
import { aiMake, type Edit } from "./input";
import { createFolds } from "./folds";
import { createLibrary } from "./library";
import { collectResult, renderNow, renderPredictions, searchClick, sourceClick } from "./panel";
import { createMenu } from "./menu";
import { createPast } from "./past";
import { createPublish } from "./publish";
import { createPurpose } from "./purpose";
import { createReading } from "./reading";
import { recorder } from "./recorder";
import { createReview } from "./review";
import { configTrouble, createSetup } from "./setup";
import { createSources } from "./sources";
import { createSpent } from "./spent";
import { createSuggest } from "./suggest";
import { textOnly } from "./text-only";
import { createWriter } from "./write";

const FLUSH_MS = 1_000;
const IDLE_MS = 4_000;
/** 쉬지 않고 쓰거나 앞의 저장이 실패했어도 이만큼 지나면 저장해 본다 */
const SAVE_MS = 30_000;

let queue: Edit[] = [];
let lastInput = 0;
/** 본문에 손으로 친 때. 넣은 AI 글은 치지 않는다. 본문을 떠나면 0 */
let lastTyped = 0;
/** 지금 선택은 사용자가 한 것이 아니라 추천 글을 넣으며 고른 빈칸이다 */
let blankPicked = false;
let idleSent = true;
/** 화면의 글이 파일과 다르다. 편집 기록이 아니라 본문으로 안다(기록은 조합이 끝나야 나온다) */
let dirty = false;
/** 저장하지 않은 글이 생긴 때, 또는 마지막으로 저장해 본 때 */
let triedAt = 0;
/** 마지막 저장이 실패했다. 저장될 때까지 막대에 남긴다 */
let saveFailed = false;
/** 글마다 마지막 커서 자리(앱이 켜져 있는 동안) */
const places = new Map<string, number>();
let opened = false;
/** 편집기에 보이는 글 */
let docPath = "";
/** 다른 글을 여는 중. 그동안 쓴 글은 어느 쪽에도 남지 않으므로 받지 않는다 */
let opening = false;
/** 글을 열 때마다 는다. 묻는 사이 다른 글을 열었으면 온 답을 그리지 않는다 */
let openSeq = 0;
/** 글을 연 뒤 커서를 옮기거나 썼다 */
let moved = false;
/** 쓰는 중에 온 알림. 다음 멈춤에 보인다 */
let pendingNotice = "";

/** 기다리던 알림이 있을 때만 띄운다. 없다고 떠 있던 다른 알림(저장 실패 등)을 지우지 않는다 */
function showPending() {
  if (pendingNotice) say(takeNotice());
}

/** 다음 멈춤에 보일 알림. 보이기 전에 다른 알림이 오면 묻히므로 온 때에 적어 둔다 */
function later(s: string) {
  pendingNotice = s;
  past.add(s);
}

/** 알림은 한 번만 보인다 */
function takeNotice(): string {
  const s = pendingNotice;
  pendingNotice = "";
  return s;
}

/** 정보 칸 "지금"에 그린 것과, 지난 자동 수집의 결과 한 줄 */
let nowShown: backend.Now | null = null;
let lastCollect = "";
/** 마지막으로 온 수집 알림. 편집을 기록하는 사이에 왔으면 그 답의 "찾는 중"은 이미 지난 것이다 */
let collected: { seq: number; hold: string | null } = { seq: 0, hold: null };
function showNow(now: backend.Now) {
  nowShown = now;
  desk.paint("now", () => renderNow($("now"), now, lastCollect));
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
/** 정보 칸을 읽는 중: 굴려 두었거나, 마지막으로 친 뒤에 그 칸에서 마우스를 움직였거나, 초점이 거기 있다 */
let panelAt = 0;
$("panel").addEventListener("pointermove", () => (panelAt = Date.now()), { passive: true });
const readingPanel = () => $("panel").scrollTop > 0 || panelAt > lastTyped || $("panel").contains(document.activeElement);

function paintWaiting() {
  if (writing()) return;
  if (waiting.size === 0 || pressing) return;
  const box = $("panel");
  const at = readingPanel() ? readingAt(box) : undefined;
  hold(box, at, paintAll, () => at && same(box, at));
}
function paintAll() {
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
const past = createPast($("past") as HTMLDetailsElement, desk);
const columns = createColumns(desk);
const blocks = createBlocks(desk);
const review = createReview(desk);
const reading = createReading(desk);
const spent = createSpent(desk);
const cards = createCards(desk, showFound);
const suggest = createSuggest(desk, cards.reveal);
const chat = createChat(desk, () => (writer?.isOpen() ? writer.marks() : null));

const rec = recorder((edits) => void queue.push(...edits));

/** AI 쓰기 칸. 편집기를 만든 뒤에 만든다 */
let writer: ReturnType<typeof createWriter> | null = null;

const view = new EditorView({
  parent: $("editor"),
  state: newState("", "왼쪽 위 글 목록에서 새 글을 만들거나 글을 여세요."),
});

const beside = createBeside(desk, columns);
// 제목은 본문과 함께 구른다. 높이는 글자 수에 따라 달라서 재어 본문을 그만큼 내린다(style.css의 --title)
view.scrollDOM.append($("title"));
new ResizeObserver(() => view.scrollDOM.style.setProperty("--title", `${$("title").offsetHeight}px`)).observe($("title"));

/** `hint`는 본문이 비었을 때만 보인다 */
function newState(doc: string, hint = "여기에 씁니다. 문장은 당신이 씁니다. 빈 줄에서 Space를 누르면 AI에게 부탁할 수 있습니다."): EditorState {
  return EditorState.create({
    doc,
    extensions: [
      // 앞의 것을 넉넉히 둔다(기본은 100번)
      history({ minDepth: 1000 }),
      keymap.of([
        { key: "Mod-o", preventDefault: true, run: () => (void openPicked(), true) },
        // 빈 줄에서 Space: 여기에 쓰는 칸을 연다(칸이 빈 채로 Space를 또 누르면 공백이 들어간다)
        {
          key: "Space",
          run: (v) => {
            const r = v.state.selection.main;
            if (!opened || !r.empty || !writer || writer.isFolded() || v.composing) return false;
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
        // 쓰는 칸이 열린 채 본문으로 돌아와 있어도 Esc로 닫는다(답을 기다리는 중이면 그만둔다)
        {
          key: "Escape",
          run: (v) => {
            if (!writer?.isOpen() || v.composing) return false;
            writer.close();
            return true;
          },
        },
        ...defaultKeymap,
        ...historyKeymap,
      ]),
      finder,
      EditorView.lineWrapping,
      EditorView.scrollMargins.of(() => ({ bottom: writer?.covers() ?? 0 })),
      cardDrop(blocks.chooseCardKind),
      textOnly(notice),
      contextMarks,
      blocks.extension,
      review.extension(),
      EditorView.contentAttributes.of({ spellcheck: "false", lang: "ko" }),
      placeholder(hint),
      EditorState.readOnly.of(!opened),
      rec,
      EditorView.updateListener.of((u) => {
        if (u.docChanged || u.selectionSet) moved = true;
        if (u.docChanged || u.selectionSet) blankPicked = u.transactions.some((tr) => tr.isUserEvent("input.ai"));
        if (u.focusChanged && !view.hasFocus) {
          lastTyped = 0;
          setTimeout(paintWaiting); // 다 쓰고 옆 칸으로 갔다: 기다리던 것을 그린다
        }
        if (u.docChanged) {
          lastInput = Date.now();
          if (u.transactions.some((tr) => tr.docChanged && tr.annotation(aiMake) === undefined)) {
            lastTyped = lastInput;
          }
          idleSent = false;
          setDirty(true);
          writer?.map(u.changes);
        } else if (u.geometryChanged || u.viewportChanged) writer?.place();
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

/** 기록과 저장은 한 번에 하나씩, 부른 차례대로 앱에 보낸다. 섞이면 앱의 사본이 화면과 어긋난다 */
let line: Promise<unknown> = Promise.resolve();
function inLine<T>(job: () => Promise<T>): Promise<T> {
  const mine = line.then(job);
  line = mine.catch(() => undefined);
  return mine;
}

const flush = (idleAt: number | null) => inLine(() => send(idleAt));
/** 조합 중인 글자까지 보낼 것에 넣는다. 부르고 나면 보낼 것을 다 더한 앱의 사본이 화면과 같다 */
const settle = () => view.plugin(rec)?.settle();

/** 모은 편집을 앱에 보낸다. 줄(inLine) 안에서만 부른다 */
async function send(idleAt: number | null) {
  if (idleAt !== null) settle();
  if (!opened || (queue.length === 0 && idleAt === null)) return;
  const path = docPath;
  let batch = queue;
  queue = [];
  const seen = collected.seq;
  try {
    const st = await backend.recordEdits(batch, idleAt !== null, path);
    batch = [];
    if (st.out_of_sync && path === docPath) {
      // 그사이 친 것도 기록한 다음(어긋난 동안 앱은 기록만 한다) 화면의 글로 맞춘다. 남겨 두면 맞춘 뒤에 두 번 들어간다
      settle();
      while (queue.length > 0) {
        batch = queue;
        queue = [];
        await backend.recordEdits(batch, false, path);
        batch = [];
        settle();
      }
      await backend.resync(view.state.doc.toString(), path);
    }
    if (path !== docPath) return; // 그사이 다른 글을 열었다
    if (st.now) {
      if (collected.seq !== seen) st.now.next.hold = collected.hold;
      showNow(st.now);
    }
    // 답을 기다리는 사이 새 카드가 왔으면 이 답의 목록은 낡았다. 알림(onCollected)이 새로 받아 그린다
    if (collected.seq === seen) showFound(st.cards, st.predictions);
    if (idleAt !== null) blocks.settle();
    if (st.review) review.show(st.review);
    // 읽힌 뒤로 글이 바뀌었는지, 주장 자리가 그대로인지 멈출 때 다시 본다(모델 호출 없음)
    if (idleAt !== null && !reading.busy()) void reading.refresh();
    if (idleAt !== null) void suggest.refresh();
    if (idleAt !== null) void beside.refresh();
    const late = idleAt !== null ? takeNotice() : "";
    // 기록은 1초마다 돈다. 방금 뜬 다른 알림을 읽기 전에 지우지 않는다
    if (late || recordFailed || (!saveFailed && Date.now() - noticedAt >= NOTICE_MS)) say(late);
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
  if (noticeStale && !saveFailed && now - noticedAt >= NOTICE_MS) notice("");
  paintWaiting();
  if (!idleSent && now - lastInput >= IDLE_MS) {
    idleSent = true;
    void flush(now).then(autosave);
  } else if (dirty && now - triedAt >= SAVE_MS) {
    void autosave();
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

/** 모은 것과 미리 찾아 둔 자료. 읽는 동안에도 오므로 desk.paint로 그려 누르던 단추와 읽던 자리를 지킨다 */
function showFound(found: backend.Card[] | null, predictions: backend.PredictView | null) {
  if (found) desk.paint("cards", () => cards.draw(found));
  if (predictions)
    desk.paint("predictions", () => {
      $("predict-count").textContent = predictions.open.length ? ` ${predictions.open.length}` : "";
      renderPredictions($("predictions"), $("predict-status"), predictions);
    });
}

/** `before`는 지금 글을 저장한 뒤, 새로 열기 전에 한다. 넘어지면 지금 글을 그대로 둔다 */
async function openPath(path: string, before?: () => Promise<void>) {
  if (opening) return;
  opening = true;
  shield();
  try {
    if (!(await leave(false))) return;
    if (opened && moved) places.set(docPath, view.state.selection.main.head);
    await before?.();
    const place = before ? path : await backend.placeDoc(path);
    if (place === null) return;
    const doc = await backend.openDoc(place);
    convert.close(); // 앞 글의 변환 화면
    publish.close();
    writer?.close();
    opened = true;
    openSeq += 1;
    docPath = doc.path;
    queue = [];
    waiting.clear(); // 앞 글의 답
    past.draw(); // 지난 알림은 글이 바뀌어도 남는다
    lastInput = lastTyped = panelAt = 0;
    idleSent = true;
    saveFailed = false;
    view.setState(newState(doc.text));
    // 쓰던 자리로, 처음 여는 글이면 끝으로. 맨 앞에 두면 이어 친 글이 첫 문장 앞에 들어간다
    const last = places.get(doc.path);
    const at = Math.min(last ?? Infinity, view.state.doc.length);
    view.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: "center" }) });
    moved = last !== undefined;
    blocks.load(doc.blocks);
    lost.show(doc.lost);
    if (doc.damaged) {
      lost.damaged(doc.damaged);
      past.add(`기록이 깨져 새로 시작했습니다: .yeobaek/${doc.damaged}`);
    }
    $("title").textContent = doc.title;
    $("title").title = doc.path;
    setDirty(false);
    lastCollect = "";
    showNow(doc.now);
    cards.clear();
    $("predictions").replaceChildren();
    showFound(doc.cards, doc.predictions);
    purpose.show(doc.purpose);
    $("purpose-edit").hidden = false;
    $("reading-section").hidden = $("spent-section").hidden = false;
    $("spent-total").textContent = "";
    $("spent").replaceChildren();
    suggest.clear();
    beside.clear();
    opening = false;
    shield();
    void spent.refresh();
    await reading.refresh();
    await suggest.refresh();
    void beside.refresh();
    chat.load(doc.chat);
    $("convert-open").hidden = $("publish-open").hidden = false;
    await review.load(doc.review);
    notice("");
    view.focus();
  } catch (e) {
    notice(before ? `되살리지 못했습니다: ${e}` : `열지 못했습니다: ${e}`);
  } finally {
    if (opening) {
      opening = false;
      shield();
      if (opened) view.focus();
    }
  }
}

const lost = createLost($("lost"), {
  read: () => view.focus(),
  // 앱이 파일을 바꾸고, 화면은 그 파일을 새로 연다
  restore: () =>
    openPath(docPath, async () => {
      const at = await backend.restoreLost(docPath);
      moved = false; // 지금 커서 자리는 바뀐 글에서 뜻이 없다
      places.set(docPath, at);
    }),
  drop: async (file) => {
    try {
      await backend.dropLost(docPath);
      lost.close();
      notice(file ? `그대로 두었습니다. 그때 글: .yeobaek/판/${file}` : "그대로 두었습니다");
    } catch (e) {
      notice(String(e));
    }
  },
});

const purpose = createPurpose({
  saved: (status) => {
    if (status.now) showNow(status.now);
  },
  failed: notice,
  closed: () => {
    view.focus();
    purposeChanged();
  },
});

/** 목적 칸이 바뀌었다: 나란히 놓은 목적을 다시 그리고, 목적이 생겼으면 이제 추천할 수 있다 */
function purposeChanged() {
  void reading.refresh();
  void suggest.refresh();
}

/** 저장했으면(또는 열린 글이 없으면) true.
 * 저장하는 사이에 더 쓴 글이 있으면 "고침"을 그대로 둔다(다음 저장에 들어간다) */
async function save(): Promise<boolean> {
  const seq = openSeq;
  return inLine(async () => {
    if (!opened) return true;
    if (seq !== openSeq) return false; // 그사이 다른 글을 열었다
    triedAt = Date.now();
    // 보내는 사이에 더 친 글과 조합 중인 글자까지 보낸 다음 저장한다
    settle();
    while (queue.length > 0) {
      await send(null);
      if (recordFailed) break; // 기록하지 못해도 글은 저장한다
      settle();
    }
    const doc = view.state.doc;
    try {
      const st = await backend.saveDoc(doc.toString(), docPath);
      const failedBefore = saveFailed;
      saveFailed = false;
      setDirty(view.state.doc !== doc);
      if (st?.notice) notice(st.notice);
      else if (failedBefore) notice("");
      return true;
    } catch (e) {
      saveFailed = true;
      setDirty(true);
      notice(String(e));
      return false;
    }
  });
}

/** 입력이 멈추거나, 창을 떠나거나, 오래 쉬지 않고 쓰면 저장한다. 앱이 갑자기 꺼져도 그때까지 쓴 글은 파일에 남는다.
 * 한글을 조합하는 중이어도 한다(편집기를 건드리지 않는다) */
async function autosave() {
  if (!opened || opening || !dirty) return;
  await save();
}

/** 이 글을 떠나도 되는가(닫기, 다른 글 열기). 고친 글과 적던 목적은 묻지 않고 저장하고, 저장하지 못했을 때만 묻는다 */
async function leave(closing: boolean): Promise<boolean> {
  await flush(null);
  while (dirty || purpose.unsaved()) { // 저장하는 사이에 더 친 글도 저장한다
    const kept = !dirty || (await save());
    if ((await purpose.save()) && kept) continue;
    const answer = await backend.askUnsaved(closing);
    if (answer !== "retry") return answer === "leave";
  }
  return true;
}

/** 창을 닫거나 앱을 끄기 전: 쓴 것을 기록하고, 고친 글이면 묻지 않고 저장한다.
 * 저장하지 못했을 때만 묻는다(저장하지 않고 닫을지). 써줘 미리보기는 본문이 아니므로 버린다 */
async function beforeClose() {
  await backend.closeAck().catch(() => undefined);
  // 무엇이 넘어져도 답은 한다. 답이 없으면 앱은 계속 묻는 중으로 알고 다시는 닫히지 않는다
  const go = await convert
    .keep()
    .catch(reportError)
    .then(() => leave(true))
    .catch(() => false);
  if (go) await backend.closeNow();
  else await backend.closeCancel().catch(() => undefined);
}

function setDirty(d: boolean) {
  if (d && !dirty) triedAt = Date.now();
  dirty = d;
  $("saved").classList.toggle("failed", opened && d && saveFailed); // 쓰는 동안에도 보인다
  $("saved").textContent = !opened ? "" : !d ? "저장됨" : saveFailed ? "저장 못 함" : "고침";
}

/** 막대에 알리고 지난 알림에 적는다. 빈 글이면 지운다 */
function notice(s: string) {
  if (s) past.add(s);
  say(s);
}

function say(s: string) {
  noticedAt = s ? Date.now() : 0;
  noticeStale = false;
  $("notice").textContent = s;
  $("notice").title = s; // 좁은 창에서는 뒤가 잘린다
}

void backend
  .onCollected(async (note) => {
    if (note.error) later(note.error);
    collected = { seq: collected.seq + 1, hold: note.hold };
    if (nowShown) nowShown.next.hold = note.hold;
    if (note.path && note.path === docPath) lastCollect = collectResult(note);
    if (!opened) return;
    if (!isIdle()) return void (note.path === docPath && note.added && cards.came(note.added)); // 다음 멈춤에 record_edits가 카드를 함께 돌려준다
    if (nowShown) showNow(nowShown);
    try {
      const seq = openSeq;
      const found = await backend.listCards();
      const predictions = await backend.predictionsView();
      if (seq !== openSeq) return; // 그사이 다른 글을 열었다
      showFound(found, predictions);
    } catch {
      // 다음 멈춤에 다시 그린다
    }
    showPending();
  })
  .catch(() => undefined);

void backend
  .onReviewed(async (note) => {
    if (note.error) later(note.error);
    if (!opened || !review.on() || !isIdle()) return; // 쓰는 중이면 다음 멈춤에 record_edits가 함께 돌려준다
    try {
      review.show(await backend.reviewView());
    } catch {
      // 다음 멈춤에 다시 그린다
    }
    showPending();
  })
  .catch(() => undefined);

void backend
  .onSuggested(async (note) => {
    if (note.error) later(note.error);
    if (!opened || !isIdle()) return; // 다음 멈춤에 그린다
    await suggest.refresh();
    showPending();
  })
  .catch(() => undefined);

void backend.onBesideLive((note) => beside.live(note.path, note.text)).catch(() => undefined);
void backend.onBeside((note) => beside.done(note.path, note.error)).catch(() => undefined);

void backend.onSpent((path) => opened && path === docPath && void spent.refresh()).catch(() => undefined);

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
      .then((c) => showFound(c, null))
      .catch(() => undefined);
  },
});
// 버튼을 눌러도 본문 선택과 초점이 그대로 있게 한다
$("ask-ai").title = `선택한 글을 AI에게 고치게 합니다 (${MOD}J)`;
$("write-how").textContent = `본문에 쓰게 하려면 빈 줄에서 Space나 ${MOD}J, 고치게 하려면 글을 선택하고 "AI"를 누르세요.`;
$("ask-ai").addEventListener("mousedown", (e) => e.preventDefault());
$("ask-ai").addEventListener("click", () => {
  const r = view.state.selection.main;
  if (!opened || r.empty || !writer) return;
  writer.open("edit", r.from, [r.from, r.to], "button");
});
view.scrollDOM.addEventListener("scroll", () => writer?.place());
window.addEventListener("resize", () => writer?.place());

$("open").addEventListener("click", () => void openPicked());
$("purpose-edit").addEventListener("click", purpose.edit);
// 카드의 출처: 브라우저로 열거나, 주소를 복사하거나, 본문에 단다. 검색 단추: 그 낱말로 브라우저에서 검색한다
$("side").addEventListener("click", (e) => {
  const words = searchClick(e.target);
  if (words) return void backend.searchWeb(words).catch((why) => notice(String(why)));
  const at = sourceClick(e.target);
  if (!at) return;
  if (at.act === "cite") void putCite(desk, at.card, at.index);
  else if (at.act === "copy") notice(copy(at.address) ? "주소를 복사했습니다" : "주소를 복사하지 못했습니다");
  else backend.openSource(at.card, at.index).catch((why) => notice(String(why)));
});
void backend.onCloseRequested(() => void beforeClose()).catch(() => undefined);
window.addEventListener("blur", () => void autosave()); // 다른 창(터미널, 다른 편집기)으로 갈 때
// 저장하지 못한 까닭(폴더 이름, 디스크)을 밖에서 고치고 돌아왔을 때. 다음 차례(30초)를 기다리지 않는다
window.addEventListener("focus", () => void (saveFailed && autosave()));
// 저장 글쇠는 초점이 옆 칸에 있거나 한글을 조합하는 중에도 듣는다(편집기는 조합 중의 글쇠를 버린다)
window.addEventListener("keydown", (e) => {
  if (!(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
  // 로마자면 글자로(자판 배열이 달라도), 한글 자판이면 자리로 본다
  if (/^[a-z]$/i.test(e.key) ? e.key.toLowerCase() !== "s" : e.code !== "KeyS") return;
  e.preventDefault();
  if (opening) return;
  void save();
  if (purpose.unsaved()) void purpose.save().then((ok) => ok && purposeChanged());
});
// 찾기도 초점이 옆 칸에 있거나 한글을 조합하는 중에 듣는다
window.addEventListener("keydown", (e) => {
  if (!(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
  if (/^[a-z]$/i.test(e.key) ? e.key.toLowerCase() !== "f" : e.code !== "KeyF") return;
  e.preventDefault();
  if (opened && !document.querySelector("main")!.inert) openFind(view);
});
window.addEventListener("beforeunload", (e) => {
  if (dirty || purpose.unsaved()) e.preventDefault();
});

createFolds($("side"));
// 적는 칸은 적은 만큼 길어진다(style.css의 field-sizing). 모르는 WebKit에서는 재어 늘린다
if (!CSS.supports("field-sizing", "content")) {
  document.addEventListener("input", (e) => {
    if (!(e.target instanceof HTMLTextAreaElement)) return;
    e.target.style.height = "auto";
    e.target.style.height = `${e.target.scrollHeight + 1}px`;
  });
}
createLibrary($("library"), desk);

const COVERS = ["setup", "sources", "convert", "publish"];
/** 덮는 화면이 열려 있거나 글을 여는 동안 뒤의 화면에 글쇠와 초점이 가지 않게 막는다 */
function shield() {
  const over = COVERS.some((id) => !$(id).hidden);
  for (const e of document.querySelectorAll<HTMLElement>("header, main, #write, #ask-ai")) e.inert = over || opening;
}
const covers = new MutationObserver(shield);
for (const id of COVERS) covers.observe($(id), { attributes: true, attributeFilter: ["hidden"] });

const setup = createSetup($("setup"), {
  openPath,
  closed: () => {
    blocks.forgetModels(); // 키나 모델을 바꿨을 수 있다
    shield();
    if (opened) view.focus();
  },
});

const out = {
  // 쓴 것까지 앱에 보낸 뒤 바꾼다
  sync: async () => {
    await flush(null);
    if (queue.length) throw new Error("방금 쓴 글을 앱에 보내지 못했습니다");
  },
  charts: blocks.charts,
  path: () => docPath,
  closed: () => {
    shield();
    $("menu-open").focus();
  },
};
const convert = createConvert($("convert"), { ...out, paper: purpose.paper });
$("convert-open").addEventListener("click", () => void convert.show());
const publish = createPublish($("publish"), out);
$("publish-open").addEventListener("click", () => void publish.show());
const sources = createSources($("sources"), () => {
  shield();
  $("menu-open").focus();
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

createMenu({ menu: "menu", button: "menu-open" }, () => view.focus());
const docs = createDocs(desk, (path) => void openPath(path));
const docsMenu = createMenu({ menu: "docs", button: "docs-open" }, () => view.focus(), () => void docs.refresh());
// 새 글: 글 목록 안의 작은 칸에 제목을 적는다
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
    docsMenu.close();
    await openPath(path);
  } catch (err) {
    notice(String(err));
  }
});

// 서재를 아직 고르지 않았으면 첫 실행 화면. 아니면 실행할 때 준 글, 없으면 서재에서 가장 최근 글을 연다
void (async () => {
  // 쓰는 화면의 글씨(설정 [editor]). 못 읽으면 기본값 그대로
  applyEditor(await backend.editorSettings().catch(() => null));
  let trouble = "";
  try {
    const v = await backend.setupView();
    library = v.library;
    if (v.config_error) trouble = configTrouble(v.config_error);
    if (v.first_run) return void (await setup.show());
  } catch {
    // 설정을 못 읽어도 글은 열 수 있다
  }
  const p = await backend.initialPath().catch(() => null);
  if (p) await openPath(p);
  // 글을 열지 못했다는 알림이 떠 있으면 덮지 않는다
  if (trouble) ($("notice").textContent ? later : notice)(trouble);
})();

// 시험에서 화면을 다루려고 연다(배포판에서도 해가 없다: 같은 창 안의 함수일 뿐이다)
Object.assign(window, { yeobaek: { view, openPath, save, flush, writer, setup, aiMake } });
