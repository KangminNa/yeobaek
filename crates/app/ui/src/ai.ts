// AI 이름을 사람이 읽는 말로. 기록에는 "연결/모델"로 남는다.

const names = new Map([
  ["claude-code", "Claude Code"],
  ["codex", "Codex"],
  ["gemini-cli", "Gemini CLI"],
]);

/** 사용자가 더한 연결의 이름을 알아 둔다 */
export function rememberAi(links: { id: string; name: string }[]) {
  for (const l of links) names.set(l.id, l.name);
}

/** 모델을 그 AI에 맡겼으면("default") AI의 이름만, CLI나 더한 연결이면 이름과 모델, 회사 API면 모델만 */
export function aiName(who: string | null | undefined): string {
  if (!who) return "";
  const at = who.indexOf("/");
  if (at < 0) return who;
  const [brain, model] = [who.slice(0, at), who.slice(at + 1)];
  const name = names.get(brain);
  if (model === "default") return name ?? (brain.startsWith("ai-") ? "지운 AI 연결" : brain);
  return name ? `${name} ${model}` : model;
}
