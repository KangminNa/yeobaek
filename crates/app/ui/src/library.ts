// 패널의 "서재": 찾기 칸, 자료 넣기, 찾은 조각(출처와 함께).
// 조각은 파일과 지난 대화에서 온 글이라 늘 textContent로 넣는다(innerHTML 금지).

import * as backend from "./backend";
import type { Desk } from "./desk";
import { el } from "./panel";

const KIND_TEXT: Record<backend.HitKind, string> = {
  material: "자료",
  writing: "내 글",
  session: "대화",
};

/** 출처를 사람 말로. Rust 쪽 library::source_label과 같은 모양 */
export function sourceLabel(h: backend.Hit): string {
  if (h.kind === "material") return h.page !== null ? `${h.title} ${h.page}쪽` : h.title;
  if (h.kind === "writing") return `「${h.title}」`;
  const who = h.speaker === "user" ? "당신이 한 말" : h.speaker === "model" ? "모델이 한 말" : "말";
  const day = h.at_ms !== null ? new Date(h.at_ms) : null;
  const when = day ? `${day.getMonth() + 1}월 ${day.getDate()}일 ` : "";
  return `${when}대화(${h.title})에서 ${who}`;
}

export function renderHits(target: HTMLElement, hits: backend.Hit[], query: string) {
  if (hits.length === 0) {
    target.replaceChildren(el("p", { class: "muted" }, `서재에서 "${query}"에 맞는 곳을 찾지 못했습니다.`));
    return;
  }
  target.replaceChildren(
    el(
      "ul",
      { class: "hits" },
      ...hits.map((h) =>
        el(
          "li",
          { class: "hit", "data-kind": h.kind },
          el("p", {}, el("span", { class: "kind" }, KIND_TEXT[h.kind]), " ", el("strong", {}, sourceLabel(h))),
          el("p", { class: "snippet" }, h.snippet),
          el("p", { class: "url" }, h.page !== null ? `${h.locator} · ${h.page}쪽` : h.locator),
        ),
      ),
    ),
  );
}

export function createLibrary(root: HTMLElement, d: Pick<Desk, "notice" | "paint">) {
  const form = root.querySelector<HTMLFormElement>("#library-search")!;
  const input = root.querySelector<HTMLInputElement>("#library-query")!;
  const add = root.querySelector<HTMLButtonElement>("#library-add")!;
  const status = root.querySelector<HTMLElement>("#library-status")!;
  const results = root.querySelector<HTMLElement>("#library-hits")!;
  // 묶음을 접어 두어도 색인하지 못한 파일을 알린다
  const fold = root.querySelector<HTMLDetailsElement>("details.fold")!;
  const place = () => (fold.open ? add : fold).after(status);
  fold.addEventListener("toggle", place);
  place();
  let seq = 0;
  /** 뒤에서 끝난 일을 알린다. 본문을 쓰는 중이면 멈춘 뒤에 */
  const say = (text: string, failed: string[] = []) =>
    d.paint("library", () => {
      status.textContent = text;
      status.title = failed.join("\n");
    });

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const q = input.value.trim();
    if (!q) return;
    const mine = ++seq;
    results.replaceChildren(el("p", { class: "muted" }, "찾는 중…"));
    try {
      const hits = await backend.searchLibrary(q);
      if (mine === seq) renderHits(results, hits, q);
    } catch (err) {
      if (mine === seq) results.replaceChildren(el("p", { class: "warn" }, String(err)));
    }
  });

  add.addEventListener("click", async () => {
    const paths = await backend.pickMaterials().catch(() => []);
    if (paths.length === 0) return;
    add.disabled = true;
    status.textContent = `자료 ${paths.length}개를 넣는 중…`;
    try {
      const r = await backend.addMaterials(paths);
      const fresh = r.added.filter((a) => !a.existed).length;
      const parts = [`자료 ${fresh}개를 넣었습니다`];
      if (r.added.length > fresh) parts.push(`${r.added.length - fresh}개는 이미 있음`);
      const failed = [...r.failed, ...r.indexed.failed];
      if (failed.length) parts.push(`읽지 못함 ${failed.length}개`);
      say(parts.join(" · "), failed);
    } catch (err) {
      say("");
      d.notice(String(err));
    } finally {
      add.disabled = false;
    }
  });

  void backend
    .onLibraryIndexed((r) => {
      if (r.read === 0 && r.removed === 0 && r.failed.length === 0) return;
      const parts: string[] = [];
      if (r.read) parts.push(`새로 읽음 ${r.read}`);
      if (r.removed) parts.push(`사라짐 ${r.removed}`);
      if (r.failed.length) parts.push(`읽지 못함 ${r.failed.length}`);
      say(`서재 색인: ${parts.join(" · ")}`, r.failed);
    })
    .catch(() => undefined);
}
