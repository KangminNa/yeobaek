import { describe, expect, it } from "vitest";
import { CHART_STYLE } from "./chart-png";
import { auditText } from "./convert";

describe("변환", () => {
  it("문장 변경 수를 숫자로 보인다", () => {
    expect(auditText({ sentences: 12, changed: 0, examples: [] })).toBe("문장 12개 확인 · 문장 변경 0곳");
    expect(auditText({ sentences: 12, changed: 2, examples: [] })).toContain("2곳");
  });
  it("도표의 네 계열에 모두 색이 있다", () => {
    for (let i = 0; i < 4; i++) expect(CHART_STYLE).toContain(`.bar.s${i}`);
  });
});
