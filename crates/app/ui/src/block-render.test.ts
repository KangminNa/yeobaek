import { describe, expect, it } from "vitest";

import { isPictureUrl, ticks, valueOf } from "./block-render";
import { blockCommand } from "./write";

describe("block-render", () => {
  it("칸의 값은 숫자가 꼭 하나일 때만(앱과 같은 규칙)", () => {
    expect(valueOf("1,234명")).toBe(1234);
    expect(valueOf("23.5%")).toBe(23.5);
    expect(valueOf("3에서 4")).toBeNull();
    expect(valueOf("처음")).toBeNull();
    expect(valueOf("−3.2%")).toBe(-3.2);
    expect(valueOf("-5명")).toBe(-5);
    expect(valueOf("2019-2023")).toBeNull();
  });

  it("세로축 눈금은 딱 떨어지는 간격으로 최댓값을 덮는다", () => {
    expect(ticks(0, 75.8, false)).toEqual([0, 20, 40, 60, 80]);
    expect(ticks(0, 1, false)).toEqual([0, 0.25, 0.5, 0.75, 1]);
    expect(ticks(0, 1234, false)).toEqual([0, 500, 1000, 1500]);
    expect(ticks(3, 2000, true)).toEqual([1, 10, 100, 1000, 10000]);
  });

  it("사진은 확인한 그림 종류의 data 주소만 그린다", () => {
    expect(isPictureUrl("data:image/png;base64,iVBORw0KGgo=")).toBe(true);
    expect(isPictureUrl("data:image/svg+xml;base64,PHN2Zz4=")).toBe(false);
    expect(isPictureUrl("https://example.org/a.png")).toBe(false);
    expect(isPictureUrl('data:image/png;base64,AA" onerror="x')).toBe(false);
    expect(isPictureUrl(null)).toBe(false);
  });

  it("/사진 명령", () => {
    expect(blockCommand("/사진 안개 낀 숲길")).toEqual(["photo", "안개 낀 숲길"]);
    expect(blockCommand("/사진기")).toBeNull();
  });
});
