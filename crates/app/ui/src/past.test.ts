import { describe, expect, it } from "vitest";
import { added, KEEP, type Past, when } from "./past";

const at = (h: number, m: number) => new Date(2026, 11, 28, h, m).getTime();

describe("지난 알림", () => {
  it("이어지는 같은 알림은 한 줄로 세고, 사이에 다른 것이 있으면 따로 둔다", () => {
    let l: Past[] = [];
    for (const [s, m] of [["가", 1], ["가", 2], ["나", 3], ["가", 4]] as const) l = added(l, s, at(14, m));
    expect(l.map((p) => [p.text, p.times])).toEqual([["가", 2], ["나", 1], ["가", 1]]);
    expect(l.map(when)).toEqual(["12/28 14:01 ~ 12/28 14:02, 2번", "12/28 14:03", "12/28 14:04"]);
  });
  it("오래된 것부터 버린다", () => {
    let l: Past[] = [];
    for (let i = 0; i < KEEP + 5; i++) l = added(l, String(i), i);
    expect([l.length, l[0].text, l.at(-1)!.text]).toEqual([KEEP, "5", String(KEEP + 4)]);
  });
});
