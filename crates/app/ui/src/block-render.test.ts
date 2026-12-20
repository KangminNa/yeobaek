import { describe, expect, it } from "vitest";

import { ticks, valueOf } from "./block-render";

describe("block-render", () => {
  it("칸의 값은 숫자가 꼭 하나일 때만(앱과 같은 규칙)", () => {
    expect(valueOf("1,234명")).toBe(1234);
    expect(valueOf("23.5%")).toBe(23.5);
    expect(valueOf("3에서 4")).toBeNull();
    expect(valueOf("처음")).toBeNull();
  });

  it("세로축 눈금은 딱 떨어지는 간격으로 최댓값을 덮는다", () => {
    expect(ticks(0, 75.8, false)).toEqual([0, 20, 40, 60, 80]);
    expect(ticks(0, 1, false)).toEqual([0, 0.25, 0.5, 0.75, 1]);
    expect(ticks(0, 1234, false)).toEqual([0, 500, 1000, 1500]);
    expect(ticks(3, 2000, true)).toEqual([1, 10, 100, 1000, 10000]);
  });
});
