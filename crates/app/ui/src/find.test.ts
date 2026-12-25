import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";

import { matchesOf, queryOf } from "./find";

const found = (doc: string, find: string) => {
  const state = EditorState.create({ doc });
  return matchesOf(state, queryOf(find)).map((m) => [m.from, state.sliceDoc(m.from, m.to)]);
};

describe("본문에서 찾기", () => {
  it("글자가 딱 맞는 곳만 찾는다", () => {
    expect(found("각자 가는 길, 간다", "가")).toEqual([[3, "가"]]);
    expect(found("가나", "ㄱ")).toEqual([]);
  });
  it("적은 그대로 찾는다: 정규식도 \\n도 아니다. 영어 대소문자는 가리지 않는다", () => {
    expect(found("a.c abc A.C \\n\n", "a.c")).toEqual([[0, "a.c"], [8, "A.C"]]);
    expect(found("a\\nb\nc", "\\n")).toEqual([[1, "\\n"]]);
  });
  it("겹치는 곳은 한 번만", () => {
    expect(found("하하하하하", "하하").length).toBe(2);
  });
  it("블록 자리 줄은 찾지 않는다. 문장 속 같은 글자는 찾는다", () => {
    expect(found("블록 앞\n[[블록 3]]\n본문의 [[블록 3]]", "블록")).toEqual([[0, "블록"], [20, "블록"]]);
  });
  it("비어 있으면 아무것도 없다", () => {
    expect(found("가", "")).toEqual([]);
  });
});
