// 글 목록: 서재의 글을 최근에 고친 것부터 보이고, 누르면 연다. 새 글도 여기에서 만든다. 열 때마다 새로 읽는다.

import * as backend from "./backend";
import { $, type Desk } from "./desk";
import { el } from "./panel";

/** 오늘이면 시각, 올해면 월일, 아니면 해까지 */
export function when(at: number, now = new Date()): string {
  const t = new Date(at);
  if (t.toDateString() === now.toDateString()) return t.toLocaleTimeString("ko-KR", { hour: "numeric", minute: "2-digit" });
  const year = t.getFullYear() === now.getFullYear() ? undefined : "numeric";
  return t.toLocaleDateString("ko-KR", { year, month: "long", day: "numeric" });
}

export function createDocs(d: Desk, open: (path: string) => void) {
  const list = $("docs-list");
  return {
    async refresh() {
      try {
        const docs = await backend.listDocs();
        list.replaceChildren(
          ...docs.map((doc) => {
            const here = d.opened() && doc.path === d.path();
            const b = el("button", { type: "button", ...(here ? { "aria-current": "true" } : {}) }, el("span", { class: "doc-title" }, doc.title), el("span", { class: "small" }, when(doc.at)));
            b.addEventListener("click", () => (here ? d.view.focus() : open(doc.path)));
            return el("li", {}, b);
          }),
        );
        if (!docs.length) list.append(el("li", {}, "아직 글이 없습니다."));
      } catch (e) {
        d.notice(`글 목록을 읽지 못했습니다: ${e}`);
      }
    },
  };
}
