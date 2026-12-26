import { describe, expect, it } from "vitest";
import { EditorState } from "@codemirror/state";

import { after } from "./cite";
import { applyEdits, editsOf, viaOf } from "./input";

const put = (doc: string, puts: { at: number; text: string }[]) =>
  EditorState.create({ doc }).update({ changes: puts.map((p) => ({ from: p.at, insert: p.text })), userEvent: "input.cite" });

describe("출처 달기", () => {
  it("커서는 단 번호 뒤, 목록 앞에 남는다", () => {
    const end = [{ at: 2, text: "[1]" }, { at: 2, text: "\n\n[1] 가, https://a.kr" }];
    expect(after(2, end)).toBe(5);
    expect(after(1, end)).toBe(1);
    expect(after(9, [{ at: 3, text: "\n[2] 나" }, { at: 8, text: "[2]" }])).toBe(9 + 6 + 3);
  });

  it("같은 자리면 번호가 먼저 들어가고, 앱이 받는 편집도 본문과 같다", () => {
    const tr = put("가나", [{ at: 2, text: "[1]" }, { at: 2, text: "\n\n[1] 가, https://a.kr" }]);
    expect(tr.newDoc.toString()).toBe("가나[1]\n\n[1] 가, https://a.kr");
    expect(viaOf(tr)).toBe("cite");
    expect(applyEdits("가나", editsOf(tr, "cite", 1))).toBe(tr.newDoc.toString());
  });
});
