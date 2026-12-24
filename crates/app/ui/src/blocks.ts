// 블록: 쓰는 칸의 /도표 /표 /인용이나 끌어다 놓은 카드로 그 자리에 자리 줄을 넣고, 만드는 동안 계속 쓸 수 있다.
// 블록을 누르면 패널 "블록"에서 말로 고치고(새 버전), 이전 버전으로 돌아가고, 캡션을 쓴다.
// 본문 안의 모습은 block-mark.ts, 패널에 그리는 일은 panel.ts의 renderBlock이 맡는다.

import * as backend from "./backend";
import { type BlockUI, blockMarks, findMarkers, marker, setBlocks } from "./block-mark";
import { CARD_MIME, closeKindMenu, type DraggedCard, encodeCard, kindsFor, openKindMenu } from "./card-drop";
import { $, type Desk } from "./desk";
import { renderBlock } from "./panel";

export function createBlocks(d: Desk) {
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
  const extension = blockMarks((id) => pickBlock(id));

  function setBlock(id: number, ui: BlockUI) {
    blockUI.set(id, ui);
    d.view.dispatch({ effects: setBlocks.of({ blocks: [[id, ui]] }) });
    if (picked !== id) return;
    // 패널을 보고 있거나 멈춰 있으면 바로, 쓰는 중이면 다음 멈춤에
    if (d.idle() || $("block-section").contains(document.activeElement)) showBlock(id);
    else blockStale = true;
  }

  /** 블록 자리 줄의 위치(맥락의 "쓰는 곳"). 지웠으면 null */
  function blockPos(id: number): number | null {
    return findMarkers(d.view.state.doc).find(([, , b]) => b === id)?.[0] ?? null;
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
    if (!d.opened()) return null;
    const seq = d.seq();
    let id: number;
    try {
      id = await backend.newBlock(kind);
    } catch (e) {
      d.notice(`블록을 만들지 못했습니다: ${e}`);
      return null;
    }
    if (seq !== d.seq()) return null;
    // 자리 줄은 한 줄을 다 쓴다: 빈 줄이면 그 줄에, 글이 있는 줄이면 그 줄 뒤에
    const doc = d.view.state.doc;
    const line = doc.lineAt(Math.min(at, doc.length));
    const from = line.length === 0 ? line.from : line.to;
    let insert = (line.length === 0 ? "" : "\n") + marker(id);
    const next = d.view.state.sliceDoc(from, from + 1);
    insert += next === "\n" ? "" : "\n";
    blockUI.set(id, { view: null, making: true, note: null });
    d.view.dispatch({
      changes: { from, insert },
      selection: { anchor: from + insert.length },
      userEvent: "input.block",
      effects: setBlocks.of({ blocks: [[id, blockUI.get(id)!]] }),
    });
    d.view.focus();
    return id;
  }

  /** 놓은 카드로 무엇을 만들지 고른다. 인용밖에 안 되면 바로 만든다 */
  function chooseCardKind(card: DraggedCard, pos: number, x: number, y: number) {
    if (!d.opened()) return;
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
    if (!btn || !li || !d.opened()) return;
    const pos = d.view.state.selection.main.head;
    const c = d.view.coordsAtPos(pos);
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
    const seq = d.seq();
    const path = d.path();
    const before = blockUI.get(id);
    setBlock(id, { view: before?.view ?? null, making: true, note: null });
    await d.flush(); // 자리 줄과 쓴 것까지 앱이 보게
    // 그사이 같은 글을 다시 열었으면 답은 그 글에 기록됐다: 앱에서 다시 읽는다
    const reread = () => {
      if (d.path() !== path) return;
      const s = d.seq();
      void backend
        .blockView(id)
        .then((v) => s === d.seq() && setBlock(id, { view: v, making: false, note: null }))
        .catch(() => {});
    };
    try {
      const v = await call();
      if (seq !== d.seq()) return reread();
      setBlock(id, { view: v, making: false, note: v.declined });
    } catch (e) {
      if (seq !== d.seq()) return reread();
      // 기다리는 동안 캡션 등을 바꿨을 수 있다: 요청 전 모습이 아니라 지금 모습(앱에서 읽은 것)으로
      const note = String(e);
      setBlock(id, { view: blockUI.get(id)?.view ?? before?.view ?? null, making: false, note });
      void backend
        .blockView(id)
        .then((v) => seq === d.seq() && setBlock(id, { view: v, making: false, note }))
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
    d.show("panel");
    $("block-section").hidden = false;
    showBlock(id);
    $("block-section").scrollIntoView({ block: "nearest" });
    const seq = d.seq();
    if (!blockUI.get(id)?.view)
      backend
        .blockView(id)
        .then((v) => {
          if (seq !== d.seq()) return; // 그사이 다른 글을 열었다
          setBlock(id, { view: v, making: blockUI.get(id)?.making ?? false, note: blockUI.get(id)?.note ?? null });
        })
        .catch((e) => d.notice(`블록을 읽지 못했습니다: ${e}`));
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
          .catch((e) => d.notice(`버전을 바꾸지 못했습니다: ${e}`)),
      caption: (text) =>
        void backend
          .setBlockCaption(id, text)
          .then((v) => setBlock(id, { ...blockUI.get(id)!, view: { ...v, declined: null, dropped: 0 } }))
          .catch((e) => d.notice(`캡션을 저장하지 못했습니다: ${e}`)),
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
        d.view.focus();
      },
    }, { choices, chosen: blockModels.get(id) ?? "" });
  }

  return {
    /** 편집기에 넣는 것(본문 안의 블록) */
    extension,
    chooseCardKind,
    make: makeBlock,
    /** 글을 열었다. 편집기를 새 글로 바꾼 뒤에 부른다 */
    load(views: backend.BlockView[]) {
      closeKindMenu();
      picked = null;
      $("block-section").hidden = true;
      blockUI = new Map(views.map((b) => [b.id, { view: b, making: false, note: null }]));
      blockModels = new Map();
      blockExclude = new Map();
      d.view.dispatch({ effects: setBlocks.of({ reset: true, blocks: [...blockUI] }) });
    },
    /** 입력이 멈췄다. 쓰는 중에 바뀐 블록을 패널에 그린다 */
    settle() {
      if (blockStale && picked !== null) showBlock(picked);
    },
    /** 키나 모델을 바꿨을 수 있다. 다음에 블록을 열 때 목록을 다시 받는다 */
    forgetModels() {
      modelLists = null;
    },
    /** 본문에 있는 도표, 나오는 차례로 */
    charts: () =>
      findMarkers(d.view.state.doc)
        .map(([, , id]) => blockUI.get(id)?.view)
        .filter((v): v is backend.BlockView => !!v?.data && v.kind === "chart"),
  };
}
