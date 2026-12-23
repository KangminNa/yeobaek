import { describe, expect, it } from "vitest";

import type { Card } from "./backend";
import { decodeCard, encodeCard, kindsFor } from "./card-drop";
import { droppable } from "./panel";

const card = (quotes: (string | null)[]): Card => ({
  id: "c1",
  kind: "evidence",
  about: "a",
  summary: "숫자 12가 있는 요약",
  sources: quotes.map((q) => ({ title: "t", locator: "u", quote: q })),
  keywords: [],
  anchor_text: "",
  status: "new",
  trigger_reason: "",
  created_at_ms: 0,
});

describe("card-drop", () => {
  it("원문 구절이 있어야 끌 수 있고, 숫자는 구절에서만 본다(요약 아님)", () => {
    expect(droppable(card([null, "  "]))).toBeNull();
    expect(droppable(card(["나무 그늘"]))).toEqual({ numbers: false });
    expect(droppable(card(["나무 그늘", "2.1도 낮았다"]))).toEqual({ numbers: true });
  });

  it("숫자가 없으면 인용만", () => {
    expect(kindsFor(false)).toEqual(["quote"]);
    expect(kindsFor(true)).toEqual(["table", "chart", "quote"]);
  });

  it("끄는 데이터는 형식이 맞을 때만 카드", () => {
    expect(decodeCard(encodeCard({ id: "c1", numbers: true }))).toEqual({ id: "c1", numbers: true });
    expect(decodeCard('{"id":"c2","numbers":"yes"}')).toEqual({ id: "c2", numbers: false });
    for (const bad of ["", "x", "{}", '{"id":""}', '{"id":3}', "null"]) expect(decodeCard(bad)).toBeNull();
  });
});
