import { describe, expect, it } from "vitest";

import { DEFAULT_EDITOR, fontStack, normalize } from "./editor-style";

describe("editor-style", () => {
  it("범위 밖 값과 빠진 값은 끝값이나 기본값으로", () => {
    expect(normalize({ size: 99, line_height: 0.1, width: 9999, font: "serif" })).toEqual({
      font: "serif",
      size: 28,
      line_height: 1.2,
      width: 1200,
    });
    expect(normalize(null)).toEqual(DEFAULT_EDITOR);
    expect(normalize({ size: Number.NaN } as never)).toEqual(DEFAULT_EDITOR);
  });

  it("직접 적은 글꼴은 따옴표로 감싸고, CSS가 될 수 없는 이름은 버린다", () => {
    expect(fontStack("Pretendard")).toMatch(/^"Pretendard", Pretendard, system-ui/);
    expect(fontStack("mono")).toMatch(/monospace$/);
    for (const bad of ['x"; color: red', "a;b", "url(x)", "}"]) {
      expect(fontStack(bad)).toBe(fontStack("sans"));
      expect(normalize({ font: bad }).font).toBe("sans");
    }
  });
});
