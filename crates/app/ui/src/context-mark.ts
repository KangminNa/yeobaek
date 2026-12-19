// 이번 요청의 맥락으로 가는 본문 문단을 편집기에 옅게 표시한다(원칙 "보이는 것이 맥락이다").
// 칸(대화창, 나중에 /써줘 칸)에 있을 때만 켜고, 칸을 떠나면 끈다. 칩에서 그 항목을 빼면 표시도 사라진다.
// 표시는 본문 글을 바꾸지 않는다(줄에 class만 붙는다).

import { RangeSetBuilder, StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView } from "@codemirror/view";

/** [from, to) 편집기 위치(UTF-16). 빈 배열이면 끈다 */
export const setContextMarks = StateEffect.define<[number, number][]>();

const line = Decoration.line({ class: "cm-context-line" });

function build(view: { state: EditorView["state"] }, ranges: [number, number][]): DecorationSet {
  const doc = view.state.doc;
  const lines = new Set<number>();
  for (const [from, to] of ranges) {
    if (from > doc.length) continue;
    const first = doc.lineAt(Math.max(0, from)).number;
    const last = doc.lineAt(Math.min(doc.length, Math.max(from, to))).number;
    for (let n = first; n <= last; n++) lines.add(n);
  }
  const b = new RangeSetBuilder<Decoration>();
  for (const n of [...lines].sort((a, c) => a - c)) {
    const l = doc.line(n);
    b.add(l.from, l.from, line);
  }
  return b.finish();
}

export const contextMarks = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(marks, tr) {
    marks = marks.map(tr.changes);
    for (const e of tr.effects) if (e.is(setContextMarks)) marks = build(tr, e.value);
    return marks;
  },
  provide: (f) => EditorView.decorations.from(f),
});
