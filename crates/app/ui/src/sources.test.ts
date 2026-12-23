import { describe, expect, it } from "vitest";

import type { SourceChange, SourceView } from "./backend";
import { preview } from "./sourceForm";
import { describe as tell } from "./sourceTalk";
import { perDay, status } from "./sources";

const s = (last: SourceView["today"]["last"]): SourceView => ({
  id: "arxiv", name: "arXiv", about: "", home: "", custom: false, watchable: false, waiting: 2, every_hours: 0, on: true, per_day: 50, today: { searches: 3, lookups: 5, last },
});

describe("sources", () => {
  it("오늘 횟수와 마지막 결과를 한 줄로", () => {
    const at_ms = new Date(2026, 11, 23, 9, 5).getTime();
    expect(status(s(null))).toBe("오늘 찾기 3/50번 · 출처 확인 5번 · 아직 부른 적 없음");
    expect(status(s({ at_ms, error: null }))).toContain("마지막 12월 23일 09:05 성공");
    expect(status({ ...s(null), every_hours: 6 })).toContain("새 글 2개 모아 둠");
    expect(status(s({ at_ms, error: "HTTP 500" }))).toContain("실패(HTTP 500)");
  });
  it("하루 횟수는 1~1000으로 맞추고 숫자가 아니면 받지 않는다", () => {
    expect([perDay("0"), perDay("12.4"), perDay("99999"), perDay(""), perDay("x")]).toEqual([1, 12, 1000, null, null]);
  });
});

describe("preview", () => {
  const f = [{ path: "C1", sample: "서울" }, { path: "YR", sample: "2024" }, { path: "note", sample: "그늘 조사 결과" }];
  it("글 하나면 제목과 글, 숫자나 여러 칸이면 한 줄", () => {
    expect(preview(f, "C1", ["note"])).toBe("서울 / 그늘 조사 결과");
    expect(preview(f, "C1", ["YR"])).toBe("서울, 2024");
    expect(preview(f, "C1", ["YR", "note"])).toBe("서울, 2024, 그늘 조사 결과");
    expect(preview(f, "C1", [])).toBe("서울");
  });
});

describe("말로 바꾸기", () => {
  it("지금 값에서 무엇이 바뀌는지 적는다", () => {
    const c = (action: SourceChange["action"], value = 0, url = "") => ({ action, id: "arxiv", name: "arXiv", value, url });
    expect(tell(c("per_day", 20), s(null))).toBe("arXiv: 하루에 찾는 횟수 50번 → 20번");
    expect(tell(c("every", 24), s(null))).toBe("arXiv: 새 글 가져오기 안 함 → 하루마다");
    expect(tell(c("remove"), s(null))).toContain("키");
    expect(tell(c("add", 0, "https://a.kr/rss"), undefined)).toContain("https://a.kr/rss");
  });
});
