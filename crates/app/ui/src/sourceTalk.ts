// 말로 자료원 바꾸기: 말을 보내면 모델이 바꿀 내용을 제안하고, 사용자가 누른 것만 적용한다.
// 적용은 화면에서 손으로 바꿀 때와 같은 길(saveSource, removeSource, 직접 등록 칸)로만 한다.

import * as backend from "./backend";
import { el } from "./panel";
import { aiName } from "./ai";

const every = (h: number) => (h === 0 ? "안 함" : h === 24 ? "하루마다" : `${h}시간마다`);

/** 제안 하나를 사람 말로. 지금 값에서 무엇이 바뀌는지 앱이 적는다(모델의 글이 아니다) */
export function describe(c: backend.SourceChange, now: backend.SourceView | undefined): string {
  switch (c.action) {
    case "on":
      return `${c.name}: 켜기`;
    case "off":
      return `${c.name}: 끄기`;
    case "per_day":
      return `${c.name}: 하루에 찾는 횟수 ${now?.per_day ?? "?"}번 → ${c.value}번`;
    case "every":
      return `${c.name}: 새 글 가져오기 ${every(now?.every_hours ?? 0)} → ${every(c.value)}`;
    case "remove":
      return `${c.name}: 지우기(저장한 키와 모아 둔 새 글도 지웁니다)`;
    case "add":
      return `새로 등록${c.name ? ` "${c.name}"` : ""}: ${c.url}`;
  }
}

interface Hooks {
  list: () => backend.SourceView[];
  draw: (next: backend.SourceView[]) => void;
  /** 직접 등록 칸을 채운다. 등록은 거기서 사용자가 누른다 */
  register: (url: string, name: string) => void;
}

export function createSourceTalk(h: Hooks) {
  const input = el("textarea", {
    rows: "2",
    maxlength: "500",
    "aria-label": "자료 찾는 곳을 어떻게 바꿀지",
    placeholder: "예: arXiv는 끄고, 나무 소식은 하루마다 새 글을 가져와 줘",
  }) as HTMLTextAreaElement;
  const send = el("button", { type: "submit" }, "제안 받기") as HTMLButtonElement;
  const msg = el("p", { class: "setup-msg", "aria-live": "polite" });
  const plan = el("div", { class: "source-plan" });
  const form = el("form", {}, input, el("div", { class: "source-row" }, el("span", {}), send)) as HTMLFormElement;
  const root = el(
    "section",
    { class: "setup-step source", id: "source-talk" },
    el("h2", {}, "말로 바꾸기"),
    el("p", {}, "바꾸고 싶은 것을 적으면 대화 모델이 바꿀 내용을 제안합니다. 직접 누른 것만 바뀝니다."),
    el(
      "p",
      { class: "muted" },
      "적은 말과 자료 찾는 곳의 목록(이름, 호스트, 켜짐, 횟수, 주기)이 모델에 갑니다. 말에 적은 주소는 호스트만 가고, 글과 키는 가지 않습니다.",
    ),
    form,
    plan,
    msg,
  );
  /** 늦게 온 답을 가린다 */
  let turn = 0;

  async function apply(c: backend.SourceChange) {
    if (c.action === "add") return h.register(c.url, c.name);
    if (c.action === "remove") return h.draw(await backend.removeSource(c.id));
    const s = h.list().find((x) => x.id === c.id);
    if (!s) throw "목록에 없는 곳입니다";
    h.draw(
      await backend.saveSource(
        s.id,
        c.action === "on" ? true : c.action === "off" ? false : s.on,
        c.action === "per_day" ? c.value : s.per_day,
        c.action === "every" ? c.value : s.every_hours,
      ),
    );
  }

  function show(p: backend.SourcePlan) {
    const easy: (() => Promise<void>)[] = [];
    const items = p.changes.map((c) => {
      const name = c.action === "add" ? "등록 칸에 넣기" : c.action === "remove" ? "지우기" : "적용";
      const text = describe(c, h.list().find((s) => s.id === c.id));
      const button = el("button", { type: "button", "aria-label": `${name}: ${text}` }, name) as HTMLButtonElement;
      const state = el("span", { class: "muted", "aria-live": "polite" });
      const run = async () => {
        if (button.disabled) return;
        button.disabled = true;
        try {
          await apply(c);
          button.hidden = true;
          msg.textContent = c.action === "add" ? "" : "누른 것만 바꿨습니다.";
          state.textContent = c.action === "add" ? "아래 칸에 넣었습니다. 확인하고 등록해 주세요." : "적용했습니다";
        } catch (err) {
          button.disabled = false;
          state.textContent = `바꾸지 못했습니다: ${err}`;
        }
      };
      button.addEventListener("click", () => void run());
      if (c.action !== "add" && c.action !== "remove") easy.push(run);
      return el("li", {}, el("span", {}, text), " ", button, state);
    });
    // 지우기와 등록은 한꺼번에 하지 않는다
    const all = el("button", { type: "button" }, `켜기·횟수·주기 ${easy.length}개 모두 적용`) as HTMLButtonElement;
    all.addEventListener("click", async () => {
      all.disabled = true;
      for (const run of easy) await run();
      all.hidden = true;
    });
    plan.replaceChildren(
      ...[
        items.length ? el("ul", {}, ...items) : null,
        easy.length > 1 ? el("p", {}, all) : null,
        p.note ? el("p", {}, `모델의 말: ${p.note}`) : null,
        p.dropped.length ? el("ul", { class: "muted source-dropped" }, ...[...new Set(p.dropped)].map((d) => el("li", {}, d))) : null,
        el("p", { class: "muted" }, `${aiName(p.model)} · 입력 ${p.usage.input} · 출력 ${p.usage.output} 토큰`),
      ].filter((x) => x !== null),
    );
    msg.textContent = items.length ? "제안입니다. 아직 바뀐 것은 없습니다." : "바꿀 것을 찾지 못했습니다. 바뀐 것은 없습니다.";
  }

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (send.disabled) return;
    const mine = ++turn;
    send.disabled = true;
    plan.replaceChildren();
    msg.textContent = "제안을 받는 중…";
    try {
      const p = await backend.planSources(input.value);
      if (mine === turn) show(p);
    } catch (err) {
      if (mine === turn) msg.textContent = String(err);
    } finally {
      send.disabled = false;
    }
  });

  return {
    root,
    reset() {
      turn++;
      form.reset();
      plan.replaceChildren();
      msg.textContent = "";
    },
  };
}
