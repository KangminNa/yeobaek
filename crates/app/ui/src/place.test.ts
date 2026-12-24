import { Text } from "@codemirror/state";
import { describe, expect, it } from "vitest";

import type { Range } from "./backend";
import { placeText, tailOf } from "./place";

const T = "추천 글이다.";
const text = (s: string) => Text.of(s.split("\n"));

/** 넣은 뒤의 본문. 고른 곳은 `<>`로 싼다 */
function put(doc: string, after: string | null, cursor: number, insert = T): string {
  const at = after === null ? null : ([doc.indexOf(after), doc.indexOf(after) + after.length] as Range);
  const p = placeText(text(doc), at, cursor, insert);
  const out = doc.slice(0, p.from) + p.insert + doc.slice(p.from);
  expect(p.insert.trim(), "앞뒤 공백만 더한다").toBe(insert);
  return `${out.slice(0, p.select[0])}<${out.slice(...p.select)}>${out.slice(p.select[1])}`;
}

describe("place", () => {
  it("이어 쓴 문단 바로 뒤에 한 문단으로 넣는다", () => {
    expect(put("가\n\n나\n\n다", "나", 0)).toBe(`가\n\n나\n\n${T}<>\n\n다`);
    expect(put("가\n\n나", "나", 0)).toBe(`가\n\n나\n\n${T}<>`);
    expect(put("가\n\n나\n\n", "나", 6)).toBe(`가\n\n나\n\n${T}<>\n\n`);
    expect(put("첫 줄\n둘째 줄\n\n나", "첫 줄\n둘째 줄", 0)).toBe(`첫 줄\n둘째 줄\n\n${T}<>\n\n나`);
  });

  it("문단에 붙은 블록은 그 문단의 것이다", () => {
    expect(put("가\n[[블록 1]]\n\n나", "가", 0)).toBe(`가\n[[블록 1]]\n\n${T}<>\n\n나`);
    expect(put("가\n[[블록 1]]\n나", "가", 0)).toBe(`가\n[[블록 1]]\n${T}<>\n나`);
  });

  it("줄만 바꿔 쓴 글이면 줄로 넣는다", () => {
    expect(put("가\n나\n다", "나", 0)).toBe(`가\n나\n${T}<>\n다`);
    expect(put("가\n나", "나", 0)).toBe(`가\n나\n${T}<>`);
    const cited = "낮았다[1].\n\n[1] 숲, https://a.example/1";
    expect(put("가\n나\n다", "나", 0, cited)).toBe("가\n나\n\n낮았다[1].<>\n\n[1] 숲, https://a.example/1\n\n다");
  });

  it("자리를 모르면 커서가 있는 문단 뒤, 빈 줄이면 그 줄에", () => {
    expect(put("", null, 0)).toBe(`${T}<>`);
    expect(put("가1\n가2\n\n나", null, 0)).toBe(`가1\n가2\n\n${T}<>\n\n나`);
    expect(put("가\n\n", null, 3)).toBe(`가\n\n${T}<>`);
    expect(put("가\n\n나", null, 2)).toBe(`가\n\n${T}<>\n\n나`);
    expect(put("가\n\n나", null, 99)).toBe(`가\n\n나\n\n${T}<>`);
    // 빈 줄 없이 길게 이어 쓴 글이면 줄이 문단이다
    const long = "글".repeat(400);
    expect(put(`${long}\n${long}\n끝`, null, 3)).toBe(`${long}\n${T}<>\n${long}\n끝`);
  });

  it("첫 빈칸을 고른다. 출처 번호와 확인 표시, 출처 목록은 빈칸이 아니다", () => {
    const blank = "2.3도 낮았다[1]. 987명[확인 필요]이 [어디에 모이는지] 모른다.\n\n[1] [PDF] 숲, https://a.example/1";
    expect(put("가", "가", 0, blank)).toBe(`가\n\n${blank.replace("[어디에 모이는지]", "<[어디에 모이는지]>")}`);
    const none = "낮았다[1].\n\n[1] [PDF] 숲, https://a.example/1";
    expect(put("가", "가", 0, none)).toBe("가\n\n낮았다[1].<>\n\n[1] [PDF] 숲, https://a.example/1");
  });

  it("앞 문단의 끝을 낱말 사이에서 자른다", () => {
    expect(tailOf(text("짧은\n문단이다."), [0, 8])).toBe("짧은 문단이다.");
    const long = `${"아주 긴 문단이다. ".repeat(20)}서 있을 이유가 없는 길이 되었다.`;
    const tail = tailOf(text(long), [0, long.length]);
    expect(tail).toMatch(/^… \S/);
    expect(tail).toMatch(/서 있을 이유가 없는 길이 되었다\.$/);
    expect(tail.length).toBeLessThanOrEqual(46);
  });
});
