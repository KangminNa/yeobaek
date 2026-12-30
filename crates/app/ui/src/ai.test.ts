import { expect, test } from "vitest";
import { aiName, rememberAi } from "./ai";

test("AI 이름을 읽는 말로 보인다", () => {
  expect(aiName("claude-code/default")).toBe("Claude Code");
  expect(aiName("claude-code/opus")).toBe("Claude Code opus");
  expect(aiName("anthropic/claude-x")).toBe("claude-x");
  expect(aiName("claude-x")).toBe("claude-x");
  expect(aiName(null)).toBe("");
  expect(aiName("ai-1/default")).toBe("지운 AI 연결");
  rememberAi([{ id: "ai-1", name: "내 AI" }]);
  expect(aiName("ai-1/default")).toBe("내 AI");
  expect(aiName("ai-1/org/model")).toBe("내 AI org/model");
});
