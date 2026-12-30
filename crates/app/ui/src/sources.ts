// 자료원 화면: 자료를 찾으러 가는 곳을 하나씩 켜고 끄고, 하루 횟수를 정하고, 오늘 부른 횟수와 마지막 결과를 본다.
// 바꾸면 바로 저장하고 바로 듣는다. 글은 늘 textContent로 넣는다.

import * as backend from "./backend";
import { el } from "./panel";
import { createSourceForm } from "./sourceForm";
import { createSourceTalk } from "./sourceTalk";

const PER_DAY = { min: 1, max: 1000 };

/** "오늘 찾기 3/200번 · 출처 확인 5번 · 마지막 12월 23일 14:05 성공" */
export function status(s: backend.SourceView): string {
  const parts = [`오늘 찾기 ${s.today.searches}/${s.per_day}번`, `출처 확인 ${s.today.lookups}번`];
  const last = s.today.last;
  if (!last) parts.push("아직 부른 적 없음");
  else {
    const t = new Date(last.at_ms);
    const two = (n: number) => String(n).padStart(2, "0");
    parts.push(
      `마지막 ${t.getMonth() + 1}월 ${t.getDate()}일 ${two(t.getHours())}:${two(t.getMinutes())} ${last.error ? `실패(${last.error})` : "성공"}`,
    );
  }
  if (s.every_hours) parts.push(`새 글 ${s.waiting}개 모아 둠`);
  return parts.join(" · ");
}

/** 새 글을 가져오는 주기(시간) */
const EVERY: [number, string][] = [
  [0, "안 함"],
  [1, "1시간마다"],
  [6, "6시간마다"],
  [24, "하루마다"],
];

/** 하루 횟수 칸의 값. 숫자가 아니면 null */
export function perDay(raw: string): number | null {
  const n = Number(raw.trim());
  if (!raw.trim() || !Number.isFinite(n)) return null;
  return Math.min(PER_DAY.max, Math.max(PER_DAY.min, Math.round(n)));
}

interface Row {
  root: HTMLElement;
  on: HTMLInputElement;
  count: HTMLInputElement;
  every: HTMLSelectElement;
  check: HTMLButtonElement;
  state: HTMLElement;
  msg: HTMLElement;
}

export function createSources(root: HTMLElement, closed: () => void) {
  const rows = new Map<string, Row>();
  let list: backend.SourceView[] = [];
  const box = el("div", {});
  const form = createSourceForm((next) => draw(next));
  const talk = createSourceTalk({ list: () => list, draw: (next) => draw(next), register: form.fill });
  const fail = el("p", { class: "setup-msg", "aria-live": "polite" });
  const close = el("button", { type: "button" }, "닫기") as HTMLButtonElement;
  root.replaceChildren(
    el(
      "div",
      { class: "setup-page" },
      el("h1", { id: "sources-title" }, "자료 찾는 곳"),
      el(
        "p",
        { class: "muted" },
        "글에 맞는 자료를 이곳들에서 찾습니다. 짧은 검색어와 자료의 번호·주소만 보내고, 본문은 보내지 않습니다. Claude Code와 Anthropic API 모델이 자료를 모을 때 이곳들을 먼저 찾고, 다른 회사 모델은 웹 검색으로만 찾습니다. 키가 필요한 등록한 곳은 Claude Code가 찾지 못합니다(키를 AI에게 보여주지 않습니다).",
      ),
      el(
        "p",
        { class: "muted" },
        "끄면 그곳에는 아무것도 보내지 않습니다. 출처 확인도 할 수 없어서, 그곳의 논문과 쪽은 카드로 나오지 않습니다. 모델 회사의 웹 검색과 내 서재는 여기서 바뀌지 않습니다.",
      ),
      talk.root,
      box,
      el(
        "p",
        { class: "muted" },
        "직접 등록한 곳은 새 글을 계속 가져올 수 있습니다. 앱이 켜져 있는 동안 정한 주기로 새 글을 이 컴퓨터에 모으고, 지금 쓰는 문단과 낱말이 두 개 이상 맞으면 카드로 보여줍니다. 모델은 쓰지 않습니다.",
      ),
      form.root,
      fail,
      el("div", { class: "setup-foot" }, close),
    ),
  );
  root.hidden = true;

  function draw(next: backend.SourceView[]) {
    list = next;
    for (const [id, r] of rows) {
      if (list.some((s) => s.id === id)) continue;
      r.root.remove();
      rows.delete(id);
    }
    for (const s of list) {
      let r = rows.get(s.id);
      if (!r) {
        r = row(s);
        rows.set(s.id, r);
        box.append(r.root);
      }
      r.on.checked = s.on;
      if (document.activeElement !== r.count) r.count.value = String(s.per_day);
      if (![...r.every.options].some((o) => o.value === String(s.every_hours))) {
        r.every.append(el("option", { value: String(s.every_hours) }, `${s.every_hours}시간마다`)); // 설정 파일에 손으로 적은 값
      }
      r.every.value = String(s.every_hours);
      r.count.disabled = r.check.disabled = r.every.disabled = !s.on;
      r.state.textContent = status(s);
    }
  }

  function row(s: backend.SourceView): Row {
    const on = el("input", { type: "checkbox", "aria-label": `${s.name} 켜기` }) as HTMLInputElement;
    const count = el("input", {
      type: "number",
      min: String(PER_DAY.min),
      max: String(PER_DAY.max),
      "aria-label": `${s.name} 하루에 찾는 횟수`,
    }) as HTMLInputElement;
    const every = el(
      "select",
      { "aria-label": `${s.name} 새 글 가져오기` },
      ...EVERY.map(([h, t]) => el("option", { value: String(h) }, t)),
    ) as HTMLSelectElement;
    const check = el("button", { type: "button" }, "연결 확인") as HTMLButtonElement;
    const state = el("p", { class: "setup-state" });
    const msg = el("p", { class: "setup-msg", "aria-live": "polite" });
    const root = el(
      "section",
      { class: "setup-step source", "data-source": s.id },
      el("h2", {}, el("label", {}, on, " ", s.name)),
      el("p", {}, s.about),
      el("p", { class: "muted" }, s.home),
      el("div", { class: "source-row" }, el("label", {}, "하루에 ", count, " 번까지 찾기"), check),
      s.watchable ? el("p", {}, el("label", {}, "새 글 가져오기 ", every)) : null,
      state,
      s.custom ? removal() : null,
      msg,
    );

    /** 지우기는 두 번 눌러야 한다. 다른 곳으로 가면 처음으로 돌아간다 */
    function removal(): HTMLElement {
      const del = el("button", { type: "button", class: "link", "aria-label": `${s.name} 지우기` }, "지우기");
      const reset = () => {
        delete del.dataset.sure;
        del.textContent = "지우기";
        del.setAttribute("aria-label", `${s.name} 지우기`);
      };
      del.addEventListener("blur", reset);
      del.addEventListener("click", async () => {
        if (!del.dataset.sure) {
          del.dataset.sure = "1";
          del.textContent = "정말 지우기(저장한 키도 지웁니다)";
          del.setAttribute("aria-label", `${s.name} 정말 지우기. 저장한 키도 지웁니다`);
          return;
        }
        try {
          draw(await backend.removeSource(s.id));
          form.said(`${s.name}: 지웠습니다.`);
        } catch (err) {
          reset();
          msg.textContent = `지우지 못했습니다: ${err}`;
        }
      });
      return del;
    }
    const now = () => list.find((x) => x.id === s.id)!;

    async function save(isOn: boolean, n: number, hours = now().every_hours) {
      const before = now().every_hours;
      try {
        draw(await backend.saveSource(s.id, isOn, n, hours));
        count.value = String(now().per_day);
        if (!isOn) msg.textContent = "껐습니다. 이제 이곳에는 아무것도 보내지 않습니다.";
        else if (hours && !before) msg.textContent = "저장했습니다. 지금 있는 글은 두고, 앞으로 올라오는 글부터 봅니다.";
        else if (!hours && before) msg.textContent = "그만 가져옵니다. 모아 둔 새 글을 지웠습니다. 카드는 그대로 있습니다.";
        else msg.textContent = "저장했습니다.";
      } catch (err) {
        draw(list); // 저장된 값으로 되돌린다
        count.value = String(now().per_day);
        msg.textContent = String(err);
      }
    }
    on.addEventListener("change", () => void save(on.checked, now().per_day));
    count.addEventListener("change", () => {
      const n = perDay(count.value);
      if (n === null) {
        count.value = String(now().per_day);
        msg.textContent = `${PER_DAY.min}에서 ${PER_DAY.max} 사이의 숫자를 적어 주세요.`;
        return;
      }
      void save(now().on, n);
    });
    every.addEventListener("change", () => void save(now().on, now().per_day, Number(every.value)));
    check.addEventListener("click", async () => {
      check.disabled = true;
      msg.textContent = "확인하는 중…";
      try {
        draw(await backend.checkSource(s.id));
        msg.textContent = "연결됩니다.";
      } catch (err) {
        msg.textContent = `연결하지 못했습니다: ${err}`;
        await backend.sourcesView().then(draw, () => {});
      } finally {
        check.disabled = !now().on;
      }
    });
    return { root, on, count, every, check, state, msg };
  }

  function hide() {
    talk.reset();
    form.reset(); // 키를 화면에 남기지 않는다
    root.hidden = true;
    closed();
  }
  close.addEventListener("click", hide);
  // 누른 단추가 잠기면 초점이 화면 밖(body)으로 빠지므로 문서에서 듣는다. 한글을 조합하는 중의 Esc는 조합을 그만두는 것이다
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.isComposing && e.keyCode !== 229 && !root.hidden) hide();
  });

  return {
    async show() {
      fail.textContent = "";
      form.reset();
      talk.reset();
      for (const r of rows.values()) r.msg.textContent = "";
      root.hidden = false;
      close.focus();
      try {
        draw(await backend.sourcesView());
        rows.get(list[0]?.id)?.on.focus();
      } catch (err) {
        fail.textContent = `자료 찾는 곳을 읽지 못했습니다: ${err}`;
      }
    },
  };
}
