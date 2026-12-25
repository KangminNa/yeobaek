// 편집기에 붙어 편집을 모은다.
//
// 한글 조합: 조합이 시작될 때 본문을 찍어 두고, 조합 중의 트랜잭션은 건너뛴다.
// 조합이 끝나면 찍어 둔 본문과 지금 본문을 비교해 편집 하나만 낸다.
// 그래서 "ㅎ → 하 → 한"이나 자모 지우기는 기록되지 않고, 조합이 끝난 "한"만 남는다.
// 다만 저장하려면 앱의 사본이 화면과 같아야 하므로, 그때만 조합 중인 글자를 지금 모양으로 낸다(settle).

import { EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";

import { type Edit, aiMake, diff, editsOf, viaOf } from "./input";

export function recorder(onEdits: (edits: Edit[]) => void, now: () => number = Date.now) {
  return ViewPlugin.fromClass(
    class {
      /** 조합이 시작될 때의 본문. 조합 중이 아니면 null */
      snapshot: string | null = null;
      readonly onEnd: () => void;

      constructor(readonly view: EditorView) {
        this.onEnd = () => setTimeout(() => this.finish(), 0);
        view.contentDOM.addEventListener("compositionend", this.onEnd);
      }

      update(u: ViewUpdate) {
        const composing = u.view.composing || u.view.compositionStarted;
        for (const tr of u.transactions) {
          if (!tr.docChanged) continue;
          if (this.snapshot !== null) {
            // 조합 중: 끝날 때 한 번에 낸다. 다만 끝난 조합을 맺기 전에 AI 글이 들어오면 먼저 맺는다.
            // 한 편집으로 뭉치면 AI가 쓴 글이 사람이 친 글로 적힌다
            if (composing || tr.annotation(aiMake) === undefined) continue;
            this.close(tr.startState.doc.toString());
          }
          if (composing || tr.isUserEvent("input.type.compose")) {
            this.snapshot = tr.startState.doc.toString();
            continue;
          }
          const via = viaOf(tr);
          if (via) onEdits(editsOf(tr, via, now()));
        }
        if (!composing) this.finish();
      }

      finish() {
        if (this.snapshot === null) return;
        if (this.view.composing || this.view.compositionStarted) return;
        this.close(this.view.state.doc.toString());
      }

      close(doc: string) {
        const e = diff(this.snapshot!, doc, now());
        this.snapshot = null;
        if (e) onEdits([e]);
      }

      /** 조합 중인 글자를 지금까지의 모양으로 낸다. 조합은 건드리지 않고, 그 뒤에 바뀐 것은 이어서 낸다 */
      settle() {
        if (this.snapshot === null) return;
        const doc = this.view.state.doc.toString();
        this.close(doc);
        this.snapshot = doc;
      }

      destroy() {
        this.view.contentDOM.removeEventListener("compositionend", this.onEnd);
      }
    },
  );
}
