// 추천 칸 아래의 "대화": 묻고 답을 그리고, 이번 물음에 함께 갈 맥락을 보여준다(보이는 것이 맥락이다).
// 물음 칸은 그 칸 맨 아래에 늘 있다. 칸에 있는 동안 본문에 들어갈 문단을 옅게 표시한다.

import * as backend from "./backend";
import { setContextMarks } from "./context-mark";
import { $, type Desk, canFocus, cursor } from "./desk";
import { renderContext, renderPrevious, renderTurns } from "./panel";

/** `writerMarks`: AI 쓰기 칸이 열려 있으면 그 칸의 맥락 문단, 아니면 null */
export function createChat(d: Desk, writerMarks: () => [number, number][] | null) {
  let turns: backend.Turn[] = [];
  let contextItems: backend.ContextItem[] = [];
  /** 이번 물음에서 뺀 맥락 항목. 보내고 나면 비운다 */
  let excluded = new Set<string>();
  let asking = false;
  /** 칸(물음 칸과 칩)에 있다. 칩을 누르면 브라우저마다 초점이 달라서(WebKit은 버튼에 초점을 주지 않는다) 따로 센다 */
  let inBox = false;

  const questionBox = () => $("question") as HTMLTextAreaElement;
  /** 방금 물은 것 */
  const lastTurn = () => $("turns").querySelector(".turn:last-child");
  /** 그 물음을 보고 있나. 위의 추천을 읽는 중이면 답이 와도 내리지 않는다 */
  function atLastTurn(): boolean {
    const turn = lastTurn()?.getBoundingClientRect();
    const seen = $("suggest-scroll").getBoundingClientRect();
    return !!turn && turn.top < seen.bottom && turn.bottom > seen.top;
  }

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
    const writing = writerMarks();
    if (d.opened() && writing) ranges = writing;
    else if (d.opened() && (asking || inBox))
      ranges = contextItems.filter((c) => !excluded.has(c.key)).flatMap((c) => c.ranges ?? []);
    d.view.dispatch({ effects: setContextMarks.of(ranges) });
  }

  /** 마지막으로 부른 것만 그린다. 앱은 차례대로 답하지 않을 수 있다 */
  let refreshed = 0;
  /** 칸에 들어오면 지금 글 기준으로 맥락을 다시 받는다 */
  async function refreshContext() {
    if (!d.opened() || asking) return;
    const seq = d.seq();
    const mine = ++refreshed;
    await d.flush();
    try {
      const v = await backend.chatView(cursor(d));
      if (seq === d.seq() && mine === refreshed && !asking) showChat(v.context);
    } catch (e) {
      d.notice(`맥락을 읽지 못했습니다: ${e}`);
    }
  }

  async function sendQuestion() {
    const box = questionBox();
    const question = box.value.trim();
    if (!d.opened() || asking || !question) return;
    const seq = d.seq();
    asking = true;
    box.disabled = true;
    // 답을 기다리는 동안 물음과 "…"을 보여준다
    const waiting: backend.Turn = {
      id: -1, at: Date.now(), question, items: [], blocked: 0, error: null, model: null, pending: true,
    };
    renderTurns($("turns"), [...turns, waiting]);
    lastTurn()?.scrollIntoView({ block: "nearest" });
    await d.flush(); // 물음에 앞서 쓴 것까지 맥락에 들어가게
    let turn: backend.Turn;
    let ok = false;
    try {
      turn = await backend.ask(question, cursor(d), [...excluded]);
      ok = true;
    } catch (e) {
      turn = { ...waiting, pending: false, error: String(e) };
    }
    if (seq !== d.seq()) return; // 그사이 다른 글을 열었다
    asking = false;
    turns = [...turns, turn];
    if (ok) excluded = new Set();
    d.paint("chat", () => {
      const follow = atLastTurn();
      if (ok) box.value = "";
      showChat(contextItems);
      if (follow) lastTurn()?.scrollIntoView({ block: "nearest" });
      void refreshContext();
      if (canFocus()) box.focus();
    });
  }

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

  return {
    /** 글을 열었다 */
    load(chat: backend.ChatView) {
      asking = false;
      turns = chat.turns;
      excluded = new Set();
      showChat(chat.context);
      renderPrevious($("previous-section"), $("previous"), chat.previous);
      $("chat-section").hidden = $("ask").hidden = false;
    },
    markContext,
  };
}
