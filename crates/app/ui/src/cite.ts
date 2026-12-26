// 출처 달기: 카드의 출처를 커서가 있는 문장에 [번호]로 달고 출처 목록에 적는다.
// 번호와 자리는 앱(cite.rs)이 변환과 같은 규칙으로 정하고, 여기서는 그대로 넣기만 한다.

import { isolateHistory } from "@codemirror/commands";
import { EditorView } from "@codemirror/view";

import * as backend from "./backend";
import { MOD, type Desk } from "./desk";

/** 넣은 뒤의 커서. 커서 자리에 넣은 번호는 커서 앞에, 거기서 시작하는 목록은 커서 뒤에 둔다 */
export function after(pos: number, puts: backend.Put[]): number {
  return puts.reduce((to, p) => (p.at < pos || (p.at === pos && p.text.startsWith("[")) ? to + p.text.length : to), pos);
}

let busy = false;

export async function putCite(d: Desk, card: string, index: number) {
  if (busy) return;
  if (!d.opened() || !d.moved()) return d.notice("출처를 달 문장에 커서를 두고 다시 눌러 주세요");
  busy = true;
  const seq = d.seq();
  try {
    if (!(await d.synced())) return d.notice("본문을 맞추는 중입니다. 잠시 뒤에 다시 눌러 주세요");
    const { doc, selection } = d.view.state;
    const c = await backend.cite(card, index, selection.main.head, d.path());
    if (seq !== d.seq()) return;
    if (d.view.composing || !d.view.state.doc.eq(doc)) return d.notice("그사이 본문이 바뀌어 달지 않았습니다. 다시 눌러 주세요");
    const { anchor, head } = d.view.state.selection.main;
    const mark = c.puts.find((p) => p.text.startsWith("["))!;
    d.view.dispatch({
      changes: c.puts.map((p) => ({ from: p.at, insert: p.text })),
      selection: { anchor: after(anchor, c.puts), head: after(head, c.puts) },
      userEvent: "input.cite",
      // 번호와 목록이 ⌘Z 한 번에 함께 빠지고, 앞뒤로 친 글은 남는다
      annotations: isolateHistory.of("full"),
      effects: EditorView.scrollIntoView(after(mark.at, c.puts), { y: "nearest", yMargin: 48 }),
    });
    d.view.focus();
    d.notice(`${c.listed ? `[${c.n}] 번호를 달고 출처 목록에 적었습니다` : `이미 목록에 있는 출처라 [${c.n}] 번호만 달았습니다`}. ${MOD}Z로 되돌립니다`);
  } catch (e) {
    if (seq === d.seq()) d.notice(`출처를 달지 못했습니다: ${e}`);
  } finally {
    busy = false;
  }
}
