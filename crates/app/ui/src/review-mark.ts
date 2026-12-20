// 검토 보기: 검토한 주장을 본문 여백에 점으로 표시한다(켰을 때만).
// ● 반박 있음, ○ 견딘 주장. 한 줄(문단)에 둘 다 있으면 ●. 점을 누르면 패널의 그 주장으로 간다.
// 주장 문장에는 옅은 밑줄만 붙는다(본문 글은 바꾸지 않는다). 편집하면 자리를 따라가고, 멈추면 앱이 다시 준다.

import { Compartment, type Extension, RangeSetBuilder, StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, GutterMarker, gutter } from "@codemirror/view";

export interface ClaimMark {
  hash: string;
  /** 편집기 위치(UTF-16 [from, to)) */
  range: [number, number];
  holds: boolean;
}

/** 표시할 주장. 빈 배열이면 지운다 */
export const setClaimMarks = StateEffect.define<ClaimMark[]>();

interface Marks {
  claims: ClaimMark[];
  deco: DecorationSet;
}

const objection = Decoration.mark({ class: "cm-claim cm-claim-objection" });
const held = Decoration.mark({ class: "cm-claim cm-claim-held" });

function build(len: number, claims: ClaimMark[]): Marks {
  const ok = claims
    .filter((c) => c.range[0] < c.range[1] && c.range[1] <= len)
    .sort((a, b) => a.range[0] - b.range[0]);
  const b = new RangeSetBuilder<Decoration>();
  for (const c of ok) b.add(c.range[0], c.range[1], c.holds ? held : objection);
  return { claims: ok, deco: b.finish() };
}

const field = StateField.define<Marks>({
  create: () => ({ claims: [], deco: Decoration.none }),
  update(m, tr) {
    for (const e of tr.effects) if (e.is(setClaimMarks)) return build(tr.state.doc.length, e.value);
    if (!tr.docChanged) return m;
    const claims = m.claims.map((c) => ({
      ...c,
      range: [tr.changes.mapPos(c.range[0], 1), tr.changes.mapPos(c.range[1], -1)] as [number, number],
    }));
    return { claims: claims.filter((c) => c.range[0] < c.range[1]), deco: m.deco.map(tr.changes) };
  },
  provide: (f) => EditorView.decorations.from(f, (m) => m.deco),
});

class Dot extends GutterMarker {
  constructor(readonly holds: boolean) {
    super();
  }
  eq(o: Dot) {
    return o.holds === this.holds;
  }
  toDOM() {
    const s = document.createElement("span");
    s.className = this.holds ? "claim-dot held" : "claim-dot objection";
    s.textContent = this.holds ? "○" : "●";
    s.title = this.holds ? "견딘 주장" : "반박 있음";
    return s;
  }
}

/** 이 줄의 주장들 */
function onLine(view: EditorView, from: number, to: number): ClaimMark[] {
  return view.state.field(field).claims.filter((c) => c.range[0] <= to && c.range[1] >= from);
}

function dots(pick: (hash: string) => void): Extension {
  return gutter({
    class: "cm-claim-gutter",
    lineMarker(view, line) {
      const here = onLine(view, line.from, line.to);
      if (!here.length) return null;
      return new Dot(here.every((c) => c.holds));
    },
    lineMarkerChange: (u) => u.transactions.some((t) => t.effects.some((e) => e.is(setClaimMarks))) || u.docChanged,
    domEventHandlers: {
      mousedown(view, line) {
        const here = onLine(view, line.from, line.to);
        // 반박 있는 주장부터
        const first = here.find((c) => !c.holds) ?? here[0];
        if (!first) return false;
        pick(first.hash);
        return true;
      },
    },
  });
}

/** 검토 보기 확장. 끄면 여백 칸까지 빠진다(본문이 옆으로 밀리지 않게) */
export function claimMarks(pick: (hash: string) => void) {
  const slot = new Compartment();
  return {
    /** 새 편집기 상태에 넣는다 */
    extension: (on: boolean): Extension => [field, slot.of(on ? dots(pick) : [])],
    /** 켜고 끈다 */
    toggle: (view: EditorView, on: boolean) => view.dispatch({ effects: slot.reconfigure(on ? dots(pick) : []) }),
  };
}
