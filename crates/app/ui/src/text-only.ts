// 본문은 글뿐이다. 그림을 붙이거나 놓으면 본문을 건드리지 않고 까닭을 알린다.
// (편집기에 맡기면 글이 없는 붙여넣기는 빈 글로 바뀌어, 고른 글만 지워진다)

import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

const PICTURE = "그림은 아직 본문에 넣지 못합니다. 글만 넣을 수 있습니다";
/** WebKit은 그림이 있어도 종류를 알려주지 않아, 빈 클립보드와 가르지 못한다. 둘 다에 맞는 말로 알린다 */
const NO_TEXT = "붙여 넣을 글이 없습니다. 그림은 아직 본문에 넣지 못합니다";

export function textOnly(notice: (s: string) => void): Extension {
  return EditorView.domEventHandlers({
    paste(e) {
      const c = e.clipboardData;
      // 글과 그림이 함께 온 것(웹에서 복사한 글)은 글을 붙인다
      if (!c || c.getData("text/plain") || c.getData("text/uri-list")) return false;
      notice(NO_TEXT);
      return true;
    },
    drop(e) {
      const files = [...(e.dataTransfer?.files ?? [])];
      const pictures = files.filter((f) => f.type.startsWith("image/"));
      if (!pictures.length) return false;
      notice(PICTURE);
      return pictures.length === files.length;
    },
  });
}
