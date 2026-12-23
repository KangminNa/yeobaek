// 본문의 블록 자리 줄(`[[블록 3]]`)을 블록으로 그린다.
// 본문 글은 그대로다(파일에는 자리 줄이 남는다). 그 줄 전체를 블록 위젯으로 바꾸고, 커서는 블록을 한 덩어리로 건너뛴다.
// 블록을 누르면 패널에 그 블록(버전, 고치기, 캡션)이 열린다. 지우면 자리 줄이 지워지고, 되돌리면 돌아온다(버전은 앱에 남는다).

import { type Extension, type Range, StateEffect, StateField, type Text } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, WidgetType } from "@codemirror/view";

import type { BlockView } from "./backend";
import { KIND_NAME, renderBlockBody } from "./block-render";

export const MARKER = /^\[\[블록 ([1-9]\d*)\]\]$/;

export const marker = (id: number) => `[[블록 ${id}]]`;

/** 화면이 아는 블록 하나: 앱이 준 것, 만드는 중인지, 방금 요청이 안 된 까닭 */
export interface BlockUI {
  view: BlockView | null;
  making: boolean;
  note: string | null;
}

/** 블록 상태를 바꾼다. `reset`이면 다른 것은 모두 지운다(글을 열 때) */
export const setBlocks = StateEffect.define<{ reset?: boolean; blocks: [number, BlockUI][] }>();

interface Blocks {
  ui: Map<number, BlockUI>;
  /** 바뀔 때마다 는다. 위젯을 다시 그릴지 정한다 */
  stamp: Map<number, number>;
  deco: DecorationSet;
}

/** 본문에서 자리 줄 찾기: [줄 시작, 줄 끝, 번호] */
export function findMarkers(doc: Text): [number, number, number][] {
  const out: [number, number, number][] = [];
  for (let n = 1; n <= doc.lines; n++) {
    const line = doc.line(n);
    if (line.length < 7 || line.length > 20) continue;
    const m = MARKER.exec(line.text);
    if (m) out.push([line.from, line.to, Number(m[1])]);
  }
  return out;
}

class BlockWidget extends WidgetType {
  constructor(
    readonly id: number,
    readonly ui: BlockUI | undefined,
    readonly stamp: number,
    readonly pick: (id: number) => void,
  ) {
    super();
  }

  eq(o: BlockWidget) {
    return o.id === this.id && o.stamp === this.stamp;
  }

  toDOM() {
    const box = document.createElement("div");
    box.className = "cm-block";
    box.dataset.id = String(this.id);
    const v = this.ui?.view;
    const head = document.createElement("p");
    head.className = "blk-head";
    head.textContent = v ? `${KIND_NAME[v.kind]} ${this.id}${v.version ? ` · v${v.version}` : ""}` : `블록 ${this.id}`;
    box.appendChild(head);
    if (v?.data) box.appendChild(renderBlockBody(v.data, v.image));
    const status = document.createElement("p");
    status.className = "blk-status";
    if (this.ui?.making) status.textContent = v?.version ? "고치는 중…" : "만드는 중… 계속 쓰셔도 됩니다";
    else if (this.ui?.note) status.textContent = `만들지 않았습니다: ${this.ui.note}`;
    else if (!this.ui) status.textContent = "이 글의 블록이 아닙니다";
    else if (!v?.version) status.textContent = "아직 만든 버전이 없습니다. 눌러서 다시 요청하세요";
    else if (!v.data) status.textContent = "이 버전의 데이터 파일을 찾지 못했습니다";
    if (status.textContent) box.appendChild(status);
    if (v?.caption) {
      const cap = document.createElement("p");
      cap.className = "blk-caption";
      cap.textContent = v.caption;
      box.appendChild(cap);
    }
    box.addEventListener("mousedown", (e) => {
      e.preventDefault();
      this.pick(this.id);
    });
    return box;
  }

  ignoreEvent(e: Event) {
    return !e.type.startsWith("drag") && e.type !== "drop"; // 블록 위에도 카드를 놓을 수 있다
  }
}

/** 블록 그리기. `pick`은 블록을 눌렀을 때 */
export function blockMarks(pick: (id: number) => void): Extension {
  const build = (doc: Text, ui: Map<number, BlockUI>, stamp: Map<number, number>): DecorationSet => {
    const ranges: Range<Decoration>[] = findMarkers(doc).map(([from, to, id]) =>
      Decoration.replace({ widget: new BlockWidget(id, ui.get(id), stamp.get(id) ?? 0, pick), block: true }).range(from, to),
    );
    return Decoration.set(ranges);
  };
  const field = StateField.define<Blocks>({
    create: (state) => ({ ui: new Map(), stamp: new Map(), deco: build(state.doc, new Map(), new Map()) }),
    update(b, tr) {
      let { ui, stamp } = b;
      let changed = false;
      for (const e of tr.effects) {
        if (!e.is(setBlocks)) continue;
        ui = e.value.reset ? new Map() : new Map(ui);
        stamp = new Map(stamp);
        for (const [id, u] of e.value.blocks) {
          ui.set(id, u);
          stamp.set(id, (stamp.get(id) ?? 0) + 1);
        }
        changed = true;
      }
      if (!changed && !tr.docChanged) return b;
      return { ui, stamp, deco: build(tr.state.doc, ui, stamp) };
    },
    provide: (f) => [
      EditorView.decorations.from(f, (b) => b.deco),
      EditorView.atomicRanges.of((v) => v.state.field(f).deco),
    ],
  });
  return field;
}
