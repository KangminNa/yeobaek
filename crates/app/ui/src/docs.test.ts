import { expect, test } from "vitest";

import { when } from "./docs";

test("오늘 고친 글은 시각, 올해는 월일, 지난 글은 해까지", () => {
  const now = new Date(2026, 11, 30, 22, 0);
  expect(when(new Date(2026, 11, 30, 9, 5).getTime(), now)).toMatch(/9:05/);
  expect(when(new Date(2026, 2, 4).getTime(), now)).toBe("3월 4일");
  expect(when(new Date(2025, 2, 4).getTime(), now)).toBe("2025년 3월 4일");
});
