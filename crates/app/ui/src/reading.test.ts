import { describe, expect, it } from "vitest";

import { few } from "./reading";

describe("reading", () => {
  it("안 읽힌 낱말은 여덟 개까지 보이고 나머지는 수로", () => {
    expect(few(["a", "b"])).toBe("a · b");
    expect(few("abcdefghij".split(""))).toBe("a · b · c · d · e · f · g · h 외 2개");
  });
});
