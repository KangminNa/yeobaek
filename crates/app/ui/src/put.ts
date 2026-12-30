// 옆 칸의 AI 글(추천 글, 같이 쓴 글)을 본문에 넣는다. 앱이 같은 글인지 확인해 AI가 쓴 글로 남긴다(session.rs).

import { isolateHistory } from "@codemirror/commands";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

import type { Range } from "./backend";
import { type Desk, MOD } from "./desk";
import { aiMake } from "./input";
import { placeText } from "./place";

/** `after` 문단 바로 뒤에, 없으면 커서가 있는 문단 뒤에(커서를 둔 적이 없으면 글 끝에) 넣는다. `make`는 그 글의 요청 번호 */
export function putText(d: Desk, after: Range | null, text: string, make: number) {
  const at = d.moved() ? d.view.state.selection.main.head : d.view.state.doc.length;
  const p = placeText(d.view.state.doc, after, at, text);
  d.view.dispatch({
    changes: { from: p.from, insert: p.insert },
    selection: { anchor: p.select[0], head: p.select[1] },
    userEvent: "input.ai",
    // 바로 이어 친 글과 한 묶음이 되면 ⌘Z 한 번에 둘 다 사라진다
    annotations: [aiMake.of(make), isolateHistory.of("full")],
    effects: EditorView.scrollIntoView(EditorSelection.range(p.from, p.from + p.insert.length), { y: "nearest", yMargin: 48 }),
  });
  d.view.focus();
  d.notice(`본문에 넣었습니다. ${MOD}Z로 되돌립니다`);
}

/** 앱이 지금 본문을 아는 채로 읽는다. 그래야 넣을 자리가 지금 본문의 자리다. 본문이 계속 바뀌거나 다른 글을 열면 null */
export async function readFresh<T>(d: Desk, read: () => Promise<T>): Promise<T | null> {
  const seq = d.seq();
  for (let i = 0; i < 20 && seq === d.seq(); i++) {
    const doc = d.view.state.doc;
    if (await d.synced()) {
      const v = await read();
      if (seq === d.seq() && d.view.state.doc === doc) return v;
    }
    await new Promise((r) => setTimeout(r, 50));
  }
  return null;
}
