// 이 글에 쓴 토큰: 두뇌를 부를 때마다 앱이 이 글의 기록에 남긴 것을 쓰임마다 더해 보인다.
// 얼마나 들었는지만 말한다. 사람과 AI의 몫을 견주거나 많고 적음을 판단하지 않는다.

import * as backend from "./backend";
import type { SpentView } from "./backend";
import { $, type Desk } from "./desk";
import { el } from "./panel";

const JOB: Record<string, string> = {
  collect: "자료 찾기",
  review: "검토",
  suggest: "추천 글",
  beside: "같이 쓰기",
  chat: "대화",
  make: "AI에게 쓰기",
  block: "블록",
  read: "독자의 눈으로",
};

/** 9,870 · 1.2만 · 82만 · 1.3억 */
export function tokens(n: number): string {
  const short = (v: number, unit: string) => `${v < 10 ? Math.floor(v * 10) / 10 : Math.floor(v).toLocaleString("ko-KR")}${unit}`;
  if (n < 10_000) return n.toLocaleString("ko-KR");
  return n < 100_000_000 ? short(n / 10_000, "만") : short(n / 100_000_000, "억");
}

export function renderSpent(target: HTMLElement, v: SpentView) {
  if (!v.total && !v.cached && !v.rows.length) {
    target.replaceChildren(el("p", { class: "muted small" }, "아직 없습니다. AI를 부르면 어디에 얼마나 들었는지 여기에 남습니다."));
    return;
  }
  const line = (name: string, how: string, n: number) =>
    el("li", {}, el("span", {}, name, el("span", { class: "muted small" }, how && ` ${how}`)), el("span", {}, tokens(n)));
  const rows = v.rows.map((r) => {
    const how = `${r.auto ? "자동" : "직접"} ${r.calls}번${r.failed ? `(실패 ${r.failed})` : ""}`;
    return line(JOB[r.job] ?? r.job, how, r.tokens);
  });
  if (v.before) rows.push(line("구분하지 않은 것", "이전 버전에서", v.before));
  const cached = v.cached ? ` 다시 읽은 것(캐시 ${tokens(v.cached)})은 뺐습니다.` : "";
  target.replaceChildren(
    el("ul", { class: "spent" }, ...rows),
    el("p", { class: "muted small" }, `입력과 출력을 더한 수입니다. 실패하거나 그만둔 것도 셉니다.${cached}`),
  );
}

export function createSpent(desk: Desk) {
  let asked = 0;
  return {
    async refresh() {
      const seq = desk.seq();
      const mine = ++asked;
      try {
        const v = await backend.spentView();
        if (seq !== desk.seq() || mine !== asked) return; // 그사이 다른 글을 열었거나 더 새로 물었다
        desk.paint("spent", () => {
          $("spent-total").textContent = v.total ? ` ${tokens(v.total)}` : "";
          renderSpent($("spent"), v);
        });
      } catch {
        // 다음 알림에 다시 그린다
      }
    },
  };
}
