// 화면 시험을 모두 돌린다: 배포판과 같은 화면을 임시 폴더에 만들어 빈 포트에 띄우고, e2e/*.cjs를 몇 개씩 동시에.
// `npm run e2e`, 몇 개만: `npm run e2e -- setup write`. 개발 서버가 떠 있어도 된다.
import { spawn } from "node:child_process";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { availableParallelism, tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, preview } from "vite";

const LIMIT_MS = 170_000;
const ui = fileURLToPath(new URL("..", import.meta.url));

const all = (await readdir(join(ui, "e2e"))).filter((f) => f.endsWith(".cjs")).map((f) => f.slice(0, -4)).sort();
const asked = process.argv.slice(2).map((a) => a.replace(/^.*\//, "").replace(/\.cjs$/, ""));
const unknown = asked.filter((a) => !all.includes(a));
if (unknown.length || !all.length) {
  console.error(`없는 화면 시험: ${unknown.join(", ")}\n있는 것: ${all.join(", ")}`);
  process.exit(1);
}
const names = asked.length ? asked : all;

const outDir = await mkdtemp(join(tmpdir(), "yeobaek-e2e-"));
const running = new Set();
let server;
const failed = [];

/** 시험 하나: 끝난 값과 찍은 글 */
function run(name, base) {
  return new Promise((done) => {
    const child = spawn(process.execPath, [join(ui, "e2e", `${name}.cjs`)], { env: { ...process.env, YEOBAEK_UI: base } });
    running.add(child);
    let out = "";
    child.stdout.on("data", (d) => (out += d));
    child.stderr.on("data", (d) => (out += d));
    const timer = setTimeout(() => {
      out += `\n${LIMIT_MS / 1000}초가 지나도 끝나지 않아 멈췄습니다`;
      child.kill("SIGKILL");
    }, LIMIT_MS);
    child.on("close", (code) => {
      clearTimeout(timer);
      running.delete(child);
      done({ ok: code === 0, out });
    });
  });
}

async function clean() {
  for (const c of running) c.kill("SIGKILL");
  await server?.close();
  await rm(outDir, { recursive: true, force: true });
}
process.once("SIGINT", () => void clean().finally(() => process.exit(130)));

try {
  await build({ root: ui, logLevel: "warn", build: { outDir, emptyOutDir: true } });
  server = await preview({ root: ui, logLevel: "warn", build: { outDir }, preview: { host: "127.0.0.1", port: 0, open: false } });
  const base = `http://127.0.0.1:${server.httpServer.address().port}`;

  const left = [...names];
  const worker = async () => {
    for (let name = left.shift(); name; name = left.shift()) {
      const { ok, out } = await run(name, base);
      console.log(`${ok ? "통과" : "실패"} ${name}`);
      if (ok) continue;
      failed.push(name);
      console.log(out.trim().split("\n").slice(-20).join("\n"));
      if (out.includes("Executable doesn't exist")) {
        console.log("\n시험용 브라우저가 없습니다. 한 번만 받으면 됩니다: npx playwright install chromium");
        left.length = 0;
      }
    }
  };
  // 시험마다 브라우저가 하나씩 뜬다
  const together = Math.min(6, Math.max(2, availableParallelism() - 1));
  await Promise.all(Array.from({ length: together }, worker));
} finally {
  await clean();
}
console.log(failed.length ? `화면 시험 실패: ${failed.join(", ")}` : `화면 시험 ${names.length}개 통과`);
process.exit(failed.length ? 1 : 0);
