// 모두 확인한다: `npm run check`. 하나가 실패해도 끝까지 돌리고, 마지막에 무엇이 실패했는지 말한다.
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const ui = fileURLToPath(new URL("..", import.meta.url));
const root = fileURLToPath(new URL("../../../..", import.meta.url));

// 빨리 끝나는 것부터
const STEPS = [
  ["Rust 꼴", root, "cargo", ["fmt", "--all", "--check"]],
  ["화면 타입", ui, "npx", ["tsc", "--noEmit"]],
  ["화면 단위 시험", ui, "npm", ["test"]],
  ["화면 시험", ui, process.execPath, ["scripts/e2e.mjs"]],
  ["Rust 검사", root, "cargo", ["clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"]],
  ["Rust 시험", root, "cargo", ["test", "--workspace", "--locked"]],
];

const results = STEPS.map(([name, cwd, cmd, args]) => {
  console.log(`\n== ${name}`);
  const start = Date.now();
  // 윈도의 npm과 npx는 셸을 거쳐야 돈다. 인자는 모두 위에 적힌 것뿐이다
  const shell = process.platform === "win32" && cmd.startsWith("np");
  const r = spawnSync(cmd, args, { cwd, stdio: "inherit", shell });
  if (r.error) console.error(`${cmd}을(를) 실행하지 못했습니다: ${r.error.message}`);
  if (r.signal === "SIGINT") process.exit(130);
  return { name, ok: r.status === 0, secs: Math.round((Date.now() - start) / 1000) };
});

console.log("");
for (const r of results) console.log(`${r.ok ? "통과" : "실패"} ${r.name} (${r.secs}초)`);
process.exit(results.every((r) => r.ok) ? 0 : 1);
