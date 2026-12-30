// 글만 읽으면(11-2): 목적도 대화도 모르는 모델이 본문만 읽고 답한 것을 목적 칸과 나란히 놓는다.
// 목적은 사용자가 쓴 것, 본문 문장(own)은 사용자의 글이라 늘 textContent로 넣는다(innerHTML 금지).

import type { ReadingView, Said } from "./backend";
import { el } from "./panel";
import { $, type Desk, jump } from "./desk";
import * as backend from "./backend";
import { aiName } from "./ai";

export interface ReadingHandlers {
  /** 본문의 그 구절로 간다(UTF-16 범위) */
  jump: (range: [number, number]) => void;
}

const time = (ms: number) =>
  new Date(ms).toLocaleString("ko-KR", { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });

function said(s: Said | null, empty: string): HTMLElement {
  if (!s) return el("span", { class: "muted" }, empty);
  if (!s.own) return el("span", {}, s.text);
  // 모델의 글이 본문을 되풀이했다: 그 자리에 사용자가 쓴 문장을 보여준다
  return el("span", { class: "read-own" }, `\u00ab${s.text}\u00bb`, el("span", { class: "kind" }, " 본문 문장"));
}

/** 낱말이 많으면 앞의 몇 개만(목적의 모든 칸에서 모은 낱말이라 길어진다) */
export function few(ws: string[], n = 8): string {
  return ws.length > n ? `${ws.slice(0, n).join(" · ")} 외 ${ws.length - n}개` : ws.join(" · ");
}

/** 읽기 전이면 설명, 읽었으면 목적과 나란히 */
export function renderReading(target: HTMLElement, status: HTMLElement, go: HTMLButtonElement, v: ReadingView, h: ReadingHandlers) {
  const short = v.chars < v.min_chars;
  go.disabled = short;
  go.textContent = v.done ? "다시 확인하기" : "확인하기";
  status.textContent = v.done
    ? `${aiName(`${v.done.brain}/${v.done.model}`)} · ${time(v.done.at)}${v.stale ? " · 그 뒤로 글이 바뀌었습니다" : ""}`
    : "";
  status.classList.toggle("stale", v.stale);

  if (!v.done) {
    target.replaceChildren(
      el("p", { class: "muted" }, "이 글을 처음 보는 AI에게 본문만 읽게 하고, 누구에게 무슨 말을 하는 글로 읽히는지 물어봅니다. 내가 적은 목적과 비교해 보세요."),
      el("p", { class: "muted small" }, short ? `${v.min_chars}자 넘게 쓰면 확인할 수 있습니다(지금 ${v.chars}자).` : ""),
    );
    return;
  }

  const rows = el(
    "div",
    { class: "read-rows" },
    el("div", { class: "read-head" }, el("span", {}, "내가 적은 목적"), el("span", {}, "AI가 읽은 내용")),
    ...v.rows.map((r) =>
      el(
        "div",
        { class: "read-row", "data-field": r.field },
        el("p", { class: "read-field" }, r.field),
        el(
          "div",
          { class: "read-pair" },
          el("div", { class: "read-purpose" }, r.purpose ? el("span", {}, r.purpose) : el("span", { class: "muted" }, "비어 있음")),
          el("div", { class: "read-model" }, said(r.read, "드러나지 않음")),
        ),
      ),
    ),
  );

  const f = v.fit;
  const total = f.covered.length + f.missing.length;
  const fit = f.has_topic
    ? el(
        "div",
        { class: "read-fit" },
        el("p", {}, `목적에 적은 낱말 가운데 드러난 것 ${f.covered.length}/${total}`, f.covered.length ? el("span", { class: "muted" }, ` · ${f.covered.join(" · ")}`) : null),
        f.missing.length ? el("p", {}, el("span", { class: "kind" }, "드러나지 않은 것"), " ", few(f.missing)) : null,
        f.avoided.length ? el("p", { class: "read-avoided" }, el("span", { class: "kind" }, "다루지 않기로 했는데 드러난 것"), " ", f.avoided.join(" · ")) : null,
      )
    : el("p", { class: "muted small" }, "목적의 \u201c한 문장으로\u201d을 채우면 비교합니다.");

  const claims = v.claims.length
    ? el(
        "ol",
        { class: "read-claims" },
        ...v.claims.map((c) => {
          const range = c.range;
          const body = said(c.said, "");
          if (!range) {
            return el("li", { class: "gone" }, body, el("span", { class: "muted small" }, " (지금 본문에서 찾지 못함)"));
          }
          const b = el("button", { type: "button", class: "read-claim", title: `본문의 \u201c${c.quote}\u201d로 갑니다` }, body) as HTMLButtonElement;
          b.addEventListener("click", () => h.jump(range));
          return el("li", {}, b);
        }),
      )
    : el("p", { class: "muted" }, "본문에서 짚은 주장이 없습니다.");

  target.replaceChildren(
    rows,
    fit,
    el("h3", {}, "AI가 짚은 주장"),
    claims,
    el("p", { class: "muted small" }, v.unquoted ? `본문에 없는 구절을 단 주장 ${v.unquoted}개는 버렸습니다.` : ""),
  );
}

/** 패널의 "글만 읽으면"(11-2). 사용자가 누를 때만 읽힌다 */
export function createReading(d: Desk) {
  let busy = false;

  function show(v: backend.ReadingView) {
    const go = $("reading-go") as HTMLButtonElement;
    renderReading($("reading"), $("reading-status"), go, v, {
      jump: (range) => jump(d, range),
    });
    if (busy) {
      go.disabled = true;
      go.textContent = "읽는 중…";
    }
  }

  async function refresh() {
    if (!d.opened()) return;
    const seq = d.seq();
    try {
      const v = await backend.readingView();
      if (seq === d.seq()) d.paint("reading", () => show(v));
    } catch {
      // 다음 멈춤에 다시 그린다
    }
  }

  async function readDraft() {
    if (!d.opened() || busy) return;
    const seq = d.seq();
    busy = true;
    const go = $("reading-go") as HTMLButtonElement;
    go.disabled = true;
    go.textContent = "읽는 중…";
    $("reading-status").textContent = "본문만 보냅니다. 목적, 제목, 대화, 모은 자료는 보내지 않습니다.";
    try {
      await d.flush(); // 읽힐 본문을 앱과 맞춘다
      const v = await backend.readDraft();
      busy = false;
      if (seq === d.seq()) d.paint("reading", () => show(v));
      else await refresh(); // 새 글의 단추를 풀어 준다
    } catch (e) {
      busy = false;
      if (seq === d.seq()) d.notice(`확인하지 못했습니다: ${e}`);
      await refresh();
    }
  }

  $("reading-go").addEventListener("click", () => void readDraft());

  return {
    /** 지금 글 기준으로 다시 그린다(모델 호출 없음) */
    refresh,
    busy: () => busy,
  };
}
