import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";

import { aiMake, applyEdits, diff, editsOf, viaOf } from "./input";

describe("diff: 조합 전후 비교", () => {
  it("조합이 끝난 한 글자만 남는다", () => {
    expect(diff("가나", "가한나", 1)).toEqual({ at_ms: 1, pos: 1, deleted: "", inserted: "한", via: "type" });
  });

  it("조합 중에 썼다 지운 자모는 남지 않는다", () => {
    // ㅎ → 하 → 한 → 하(자모 지우기) → 할: 결과만 본다
    expect(diff("", "할", 0)?.inserted).toBe("할");
  });

  it("조합으로 아무것도 바뀌지 않으면 편집이 없다", () => {
    expect(diff("같다", "같다", 0)).toBeNull();
  });

  it("선택한 글자를 조합으로 덮으면 지운 글과 넣은 글이 함께 남는다", () => {
    expect(diff("나는 사과", "나는 배", 0)).toMatchObject({ pos: 3, deleted: "사과", inserted: "배" });
  });

  it("지우기만 있으면 delete로 남는다", () => {
    expect(diff("가나다", "가다", 0)?.via).toBe("delete");
  });

  it("이모지(서로게이트 쌍)를 가르지 않는다", () => {
    const e = diff("a😀b", "a😃b", 0)!;
    expect(e.deleted).toBe("😀");
    expect(e.inserted).toBe("😃");
    expect(applyEdits("a😀b", [e])).toBe("a😃b");
  });
});

describe("editsOf: 트랜잭션 → 편집", () => {
  it("여러 변경을 뒤에서부터 내보내서 차례로 적용해도 맞는다", () => {
    const start = EditorState.create({ doc: "abc def" });
    const tr = start.update({
      changes: [
        { from: 0, to: 1, insert: "A" },
        { from: 4, to: 5, insert: "D" },
      ],
      userEvent: "input.type",
    });
    const edits = editsOf(tr, viaOf(tr)!, 5);
    expect(edits.map((e) => e.pos)).toEqual([4, 0]);
    expect(applyEdits("abc def", edits)).toBe(tr.newDoc.toString());
  });

  it("userEvent로 출처를 정한다", () => {
    const s = EditorState.create({ doc: "가" });
    const ev = (userEvent?: string) =>
      viaOf(s.update({ changes: { from: 0, insert: "x" }, userEvent }));
    expect(ev("input.type")).toBe("type");
    expect(ev("input.paste")).toBe("paste");
    expect(ev("input.replace")).toBe("replace");
    expect(ev("input.replace.all")).toBe("replace");
    expect(ev("delete.backward")).toBe("delete");
    expect(ev("undo")).toBe("undo");
    expect(ev(undefined)).toBeNull();
  });
});

describe("viaOf, editsOf: 써줘 넣기", () => {
  it("넣기는 ai_write, 고치기는 ai_edit이고 요청 번호가 실린다", () => {
    const st = EditorState.create({ doc: "가나다" });
    const tr = st.update({
      changes: { from: 3, insert: " AI 글" },
      userEvent: "input.ai",
      annotations: aiMake.of(7),
    });
    expect(viaOf(tr)).toBe("ai_write");
    expect(editsOf(tr, "ai_write", 1)).toEqual([
      { at_ms: 1, pos: 3, deleted: "", inserted: " AI 글", via: "ai_write", make: 7 },
    ]);
    const tr2 = st.update({
      changes: { from: 0, to: 2, insert: "고친" },
      userEvent: "input.ai.edit",
      annotations: aiMake.of(8),
    });
    expect(viaOf(tr2)).toBe("ai_edit");
    expect(editsOf(tr2, "ai_edit", 1)[0].make).toBe(8);
  });

  it("블록 자리 줄 넣기는 block이다", () => {
    const st = EditorState.create({ doc: "가" });
    const tr = st.update({ changes: { from: 1, insert: "\n[[블록 3]]" }, userEvent: "input.block" });
    expect(viaOf(tr)).toBe("block");
    expect(editsOf(tr, "block", 1)).toEqual([{ at_ms: 1, pos: 1, deleted: "", inserted: "\n[[블록 3]]", via: "block" }]);
  });

  it("타이핑에는 요청 번호가 붙지 않는다", () => {
    const st = EditorState.create({ doc: "" });
    const tr = st.update({ changes: { from: 0, insert: "가" }, userEvent: "input.type", annotations: aiMake.of(1) });
    expect(editsOf(tr, viaOf(tr)!, 1)[0].make).toBeUndefined();
  });
});
