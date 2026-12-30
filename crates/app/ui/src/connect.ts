// 설정의 "AI 연결": 지금 쓰는 모델 하나를 고르고, CLI로 또는 API로 AI를 잇는다.
//
// - CLI: 이 컴퓨터에 깔려 로그인된 것(Claude Code, Codex, Gemini CLI)과 사용자가 적은 명령. 키가 필요 없다.
//   설치와 로그인은 단추를 누르면 앱이 터미널을 열어 시작하고, 로그인 자체는 그 CLI가 한다. 끝나면 화면이 저절로 바뀐다.
// - API: 회사 셋의 키와, 사용자가 더한 OpenAI 호환 주소.
// - 키는 저장을 누를 때 한 번 앱으로 건너가고 입력칸은 곧바로 비운다. 화면으로 돌아오지 않는다.
// - 사용자가 고른 AI를 몰래 바꾸지 않는다. 첫 실행에서 쓸 수 있는 것이 하나뿐일 때만 골라 주고 그렇게 말한다.

import * as backend from "./backend";
import { el } from "./panel";

export interface ConnectDeps {
  view: () => backend.SetupView | null;
  set: (v: backend.SetupView) => void;
  busy: () => boolean;
  /** 하나씩 한다. 앞뒤로 화면을 다시 그린다 */
  run: (f: () => Promise<void>) => Promise<void>;
  draw: () => void;
}

type Role = keyof backend.Models;
const WRITING: Role[] = ["chat", "auto", "make"];
const ROLES: [Role, string, string][] = [
  ["chat", "대화", "질문하고 답을 받을 때"],
  ["auto", "자료 찾기와 자동 추천", "쓰는 동안 자동으로 할 때. 하루 사용량에 한도가 있습니다"],
  ["make", "글쓰기", "AI에게 쓰기, 블록, 추천받기를 누를 때"],
  ["photo", "그림", "/사진으로 그림을 만들 때. OpenAI나 Google의 API 키가 필요합니다"],
];
/** 스스로 웹을 검색하는 AI. 그 밖에는 앱이 자료 찾는 곳에서 대신 찾는다 */
const SEARCHES = ["anthropic", "openai", "google", "claude-code", "mock"];
const PRESETS: { name: string; url: string; hint: string }[] = [
  { name: "OpenRouter", url: "https://openrouter.ai/api/v1", hint: "여러 회사의 모델을 키 하나로 씁니다." },
  { name: "Ollama", url: "http://localhost:11434/v1", hint: "내 컴퓨터에서 실행하는 모델이라 키가 필요 없습니다. 긴 글이 잘리지 않게 Ollama 설정에서 문맥 길이(context length)를 32k쯤으로 올려 두세요." },
  { name: "LM Studio", url: "http://localhost:1234/v1", hint: "내 컴퓨터에서 실행하는 모델이라 키가 필요 없습니다. LM Studio에서 서버를 켜고 문맥 길이를 넉넉히 잡아 두세요." },
];

const STATES: Record<backend.CliView["state"], string> = {
  missing: "설치되어 있지 않습니다.",
  logged_out: "설치되어 있지만 로그인하지 않았습니다.",
  installed: "설치되어 있습니다. 로그인했는지는 \u201c연결 확인\u201d을 눌러야 알 수 있습니다.",
  ready: "로그인되어 있습니다.",
};
const CONNECT: Record<backend.CliView["state"], string> = {
  missing: "설치하고 로그인하기",
  logged_out: "로그인하기",
  installed: "로그인하기",
  ready: "다시 로그인하기",
};
const usableCli = (c: backend.CliView) => c.state === "ready" || c.state === "installed";
/** 터미널에서 끝났는지 묻는 사이와, 그만 묻는 때 */
const ASK_EVERY = 2000;
const ASK_UNTIL = 15 * 60_000;

const provider = (model: string) => model.split("/")[0];

export function createConnect(d: ConnectDeps) {
  let fetched: Awaited<ReturnType<typeof backend.modelChoices>> | null = null;
  let loading = false;
  let checkedAt = 0;
  let firstTime = false;
  /** 터미널을 열어 준 CLI. 끝나기를 기다린다 */
  let waiting: { id: string; was: backend.CliView["state"] } | null = null;
  let tab: "cli" | "api" = "cli";
  /** 사용자가 고른 탭은 바꾸지 않는다 */
  let tabChosen = false;

  // 지금 쓰는 모델
  const main = el("select", { "data-role": "all", "aria-label": "지금 쓰는 모델" }) as HTMLSelectElement;
  const check = el("button", { type: "button" }, "연결 확인") as HTMLButtonElement;
  const looks = el("p", { class: "muted" });
  const msg = el("p", { class: "setup-msg", "aria-live": "polite" });
  const needText = el("p", { "aria-live": "polite" });
  const needGo = el("button", { type: "button", class: "primary" }) as HTMLButtonElement;
  const need = el("div", { class: "setup-need" }, needText, needGo);
  const selects = ROLES.map(([role]) => el("select", { "data-role": role }) as HTMLSelectElement);
  const noKeys = ROLES.map(([role]) => el("span", { class: "setup-nokey", id: `setup-nokey-${role}` }));
  selects.forEach((s, i) => {
    s.setAttribute("aria-describedby", noKeys[i].id);
    s.setAttribute("aria-label", ROLES[i][1]);
  });
  const each = el(
    "details",
    { class: "setup-each" },
    el("summary", {}, "기능마다 다른 모델 쓰기"),
    el(
      "dl",
      { class: "setup-roles" },
      ...ROLES.flatMap(([, name, hint], i) => [
        el("dt", {}, name),
        el("dd", {}, selects[i], noKeys[i], el("span", { class: "muted" }, hint)),
      ]),
    ),
  ) as HTMLDetailsElement;

  // 두 길
  const tabs = (["cli", "api"] as const).map((id) => {
    const b = el(
      "button",
      { type: "button", role: "tab", id: `ai-tab-${id}`, "aria-controls": `ai-${id}` },
      id === "cli" ? "CLI로 연결" : "API로 연결",
    ) as HTMLButtonElement;
    b.addEventListener("click", () => {
      tab = id;
      tabChosen = true;
      drawTabs();
    });
    b.addEventListener("keydown", (e) => {
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      const other = tabs[id === "cli" ? 1 : 0];
      other.click();
      other.focus();
    });
    return b;
  });
  const cliList = el("ul", { class: "ai-list" });
  const again = el("button", { type: "button" }, "다시 확인") as HTMLButtonElement;
  const cliForm = form("cli");
  const cliPane = el(
    "div",
    { id: "ai-cli", role: "tabpanel", "aria-labelledby": "ai-tab-cli" },
    el("p", { class: "muted" }, "이 컴퓨터에 설치하고 로그인한 AI 프로그램을 그대로 씁니다. API 키는 필요 없고, 여백은 로그인 정보를 읽지 않습니다."),
    cliList,
    el("p", {}, again),
    cliForm.root,
  );
  const keyRows = new Map<string, KeyRow>();
  const keyList = el("div", {});
  const apiList = el("ul", { class: "ai-list" });
  const apiForm = form("api");
  const apiPane = el(
    "div",
    { id: "ai-api", role: "tabpanel", "aria-labelledby": "ai-tab-api" },
    el("p", { class: "muted" }, "AI 회사에서 받은 API 키로 씁니다. 키는 이 컴퓨터의 키체인에만 저장합니다."),
    keyList,
    apiList,
    apiForm.root,
  );

  const root = el(
    "div",
    { class: "ai" },
    el("div", { class: "setup-row ai-now" }, el("span", {}, "지금 쓰는 모델"), main, check),
    msg,
    need,
    looks,
    each,
    el("div", { class: "ai-tabs", role: "tablist", "aria-label": "AI를 연결하는 방법" }, ...tabs),
    cliPane,
    apiPane,
  );

  function drawTabs() {
    tabs.forEach((b, i) => {
      const on = (i === 0) === (tab === "cli");
      b.setAttribute("aria-selected", String(on));
      b.tabIndex = on ? 0 : -1;
    });
    cliPane.hidden = tab !== "cli";
    apiPane.hidden = tab !== "api";
  }

  /** 이 역할로 고른 모델의 회사 키가 없으면 그 회사. CLI와 더한 연결, 고르지 않은 그림은 키가 필요 없다 */
  function lacks(role: Role): backend.ProviderKey | undefined {
    const v = d.view()!;
    return v.keys.find((k) => k.provider === provider(v.models[role]) && k.source === "missing");
  }
  const lacking = () => WRITING.filter((r) => lacks(r));
  /** 바로 쓸 수 있는 CLI. 로그인한 것을 먼저 */
  const usable = () => {
    const all = fetched?.clis ?? [];
    return all.find((c) => c.state === "ready") ?? all.find((c) => c.state === "installed");
  };
  const using = (id: string) => WRITING.every((r) => provider(d.view()!.models[r]) === id);

  function options(sel: HTMLSelectElement, list: backend.Choice[], now: string) {
    sel.replaceChildren(
      ...list.map((c) => {
        const o = el("option", { value: c.id }, c.label) as HTMLOptionElement;
        o.selected = c.id === now;
        return o;
      }),
    );
    sel.disabled = d.busy();
  }

  function draw() {
    const v = d.view();
    if (!v) return;
    const all = [...(fetched?.choices ?? v.choices)];
    for (const c of v.choices) if (!all.some((a) => a.id === c.id)) all.push(c);
    const images = [{ id: "", label: "쓰지 않음" }, ...(fetched?.images ?? v.images)];
    for (const c of v.images) if (!images.some((a) => a.id === c.id)) images.push(c);

    const same = WRITING.every((r) => v.models[r] === v.models.chat);
    options(main, same ? all : [{ id: "", label: "기능마다 다름" }, ...all], same ? v.models.chat : "");
    ROLES.forEach(([role], i) => {
      options(selects[i], role === "photo" ? images : all, v.models[role]);
      const k = lacks(role);
      noKeys[i].textContent = k ? `${k.name} API 키가 없습니다` : "";
    });
    const missing = lacking();
    check.disabled = d.busy() || checking || !!lacks("chat");

    const helped = (["auto", "make"] as Role[]).some((r) => !SEARCHES.includes(provider(v.models[r])));
    looks.hidden = !helped;
    looks.textContent =
      "이 AI로 쓰면 자료는 앱이 켜 둔 \u201c자료 찾는 곳\u201d(논문, 백과, 책, 통계, 직접 등록한 곳)에서 찾습니다. 웹 전체를 검색하지는 않습니다.";

    // 고른 모델을 쓸 수 없을 때 할 일
    const cli = usable();
    need.hidden = !missing.length || !fetched;
    if (!need.hidden) {
      const names = missing.length === WRITING.length ? "고른 모델" : ROLES.filter(([r]) => missing.includes(r)).map(([, n]) => n).join(", ") + "에 고른 모델";
      needText.textContent = `${names}은 API 키가 없어서 쓸 수 없습니다. ${cli ? `이 컴퓨터에 있는 ${cli.name}로 바꾸면 키 없이 쓸 수 있습니다.` : "아래에서 CLI를 연결하거나 API 키를 넣어 주세요."}`;
      needGo.hidden = !cli;
      needGo.textContent = cli ? `${cli.name}로 바꾸기` : "";
      needGo.disabled = d.busy();
    }

    drawClis(v);
    drawApis(v);
    if (!tabChosen) {
      const p = provider(v.models.chat);
      const link = v.links.find((l) => l.id === p);
      const api = link ? link.kind === "api" : v.keys.some((k) => k.provider === p && k.source !== "missing");
      tab = api ? "api" : "cli";
    }
    drawTabs();
    cliForm.draw();
    apiForm.draw();
  }

  /** 다시 그려도 펴 둔 설치 방법과 초점이 그대로 있게 줄을 다시 만들지 않는다 */
  const rows = new Map<string, { root: HTMLElement; sign: string }>();
  function keep(id: string, sign: string, make: () => HTMLElement): HTMLElement {
    const have = rows.get(id);
    if (have?.sign === sign) return have.root;
    const root = make();
    rows.set(id, { root, sign });
    return root;
  }
  function place(list: HTMLElement, items: HTMLElement[]) {
    const same = list.children.length === items.length && items.every((x, i) => list.children[i] === x);
    if (!same) list.replaceChildren(...items);
  }

  function useButton(id: string): HTMLElement {
    if (using(id)) return el("span", { class: "ai-using" }, "지금 쓰는 AI");
    const b = el("button", { type: "button", class: "primary" }, "이 AI로 쓰기") as HTMLButtonElement;
    b.addEventListener("click", async () => {
      const first = fetched?.choices.find((c) => provider(c.id) === id);
      if (first) await useAll(first.id);
      main.focus();
    });
    return b;
  }

  const tell = (id: string, text: string) => {
    const at = rows.get(id)?.root.querySelector(".setup-msg");
    if (at) at.textContent = text;
  };

  /** 터미널을 열고, 상태가 바뀔 때까지 가볍게 물어본다. 하나만 기다린다 */
  async function connect(c: backend.CliView) {
    tell(c.id, "터미널을 여는 중…");
    try {
      await backend.connectCli(c.id);
    } catch (e) {
      return tell(c.id, String(e));
    }
    if (c.state === "ready" || c.id === "gemini-cli")
      tell(c.id, "터미널을 열었습니다. 로그인을 마치면 위의 \u201c연결 확인\u201d을 눌러 보세요.");
    else tell(c.id, "터미널을 열었습니다. 브라우저가 열리면 로그인하세요. 끝나면 여기가 저절로 바뀝니다.");
    if (usableCli(c)) return;
    const mine = (waiting = { id: c.id, was: c.state });
    const until = Date.now() + ASK_UNTIL;
    while (waiting === mine && Date.now() < until && !root.closest("[hidden]")) {
      await new Promise((r) => setTimeout(r, ASK_EVERY));
      const now = await backend.cliState(c.id).catch(() => mine.was);
      if (waiting !== mine || now === mine.was) continue;
      mine.was = now;
      const done = now === "ready" || now === "installed";
      await load(done ? c.id : undefined);
      if (done) break;
      tell(c.id, "설치했습니다. 이어서 브라우저가 열리면 로그인하세요.");
    }
    if (waiting === mine) waiting = null;
  }

  function command(text: string): HTMLElement {
    const code = el("code", {}, text);
    const copy = el("button", { type: "button" }, "복사") as HTMLButtonElement;
    copy.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(text);
        copy.textContent = "복사했습니다";
      } catch {
        // 복사할 수 없으면 골라 두어 ⌘C로 복사하게 한다
        getSelection()?.selectAllChildren(code);
        copy.textContent = "골라 두었습니다. ⌘C(Ctrl+C)로 복사하세요";
      }
      setTimeout(() => (copy.textContent = "복사"), 4000);
    });
    return el("div", { class: "ai-command" }, code, copy);
  }

  function drawClis(v: backend.SetupView) {
    again.disabled = loading;
    again.textContent = loading ? "확인하는 중…" : "다시 확인";
    const items: HTMLElement[] = [];
    if (!fetched) items.push(keep("wait", "", () => el("li", { class: "muted" }, "설치된 CLI를 찾는 중입니다…")));
    const none = !!fetched && !usable();
    for (const c of fetched?.clis ?? []) {
      const sign = `${c.state} ${using(c.id)} ${none}`;
      items.push(
        keep(c.id, sign, () => {
          const li = el("li", { "data-cli": c.id }, el("h3", {}, c.name));
          const use = usableCli(c) ? [useButton(c.id)] : [];
          const go = el("button", { type: "button" }, CONNECT[c.state]) as HTMLButtonElement;
          // 쓸 수 있는 AI가 아직 없으면 이것이 할 일이다
          if (none && (c.id === "claude-code" || c.state === "logged_out")) go.className = "primary";
          go.addEventListener("click", () => void connect(c));
          li.append(
            el("p", {}, STATES[c.state]),
            el("div", { class: "setup-row" }, ...use, go),
            el("p", { class: "setup-msg", "aria-live": "polite" }),
          );
          if (!usableCli(c))
            li.append(
              el(
                "details",
                {},
                el("summary", {}, "터미널 명령 보기"),
                el("p", {}, "터미널에 붙여 넣으세요."),
                ...(c.state === "missing" ? [command(c.install)] : []),
                command(c.login),
              ),
            );
          return li;
        }),
      );
    }
    for (const l of v.links.filter((l) => l.kind === "cli")) items.push(linkRow(l, l.command));
    place(cliList, items);
  }

  function linkRow(l: backend.LinkView, about: string): HTMLElement {
    const has = fetched?.choices.some((c) => provider(c.id) === l.id);
    return keep(l.id, `${using(l.id)} ${has} ${l.name} ${about}`, () => {
      const del = el("button", { type: "button" }, "지우기") as HTMLButtonElement;
      const why = el("p", { class: "setup-msg", "aria-live": "polite" });
      let sure = false;
      del.addEventListener("click", () => {
        if (!sure) {
          sure = true;
          del.textContent = "정말 지우기";
          return;
        }
        void d.run(async () => {
          try {
            d.set(await backend.removeAi(l.id));
            void load();
          } catch (e) {
            why.textContent = String(e);
            sure = false;
            del.textContent = "지우기";
          }
        });
      });
      del.addEventListener("blur", () => {
        sure = false;
        del.textContent = "지우기";
      });
      return el(
        "li",
        { "data-link": l.id },
        el("h3", {}, l.name),
        el("p", { class: "ai-about" }, about),
        el("div", { class: "setup-row" }, ...(has ? [useButton(l.id)] : []), del),
        why,
      );
    });
  }

  function drawApis(v: backend.SetupView) {
    for (const k of v.keys) {
      let row = keyRows.get(k.provider);
      if (!row) {
        row = keyRow(k);
        keyRows.set(k.provider, row);
        keyList.append(row.root);
      }
      row.state.textContent =
        k.source === "keychain"
          ? "키가 저장되어 있습니다."
          : k.source === "environment"
            ? "이 컴퓨터의 환경 변수에 있는 키를 씁니다."
            : "";
      row.input.placeholder = k.source === "keychain" ? "새 키로 바꾸기" : k.placeholder === "…" ? "API 키" : k.placeholder;
      row.del.hidden = k.source !== "keychain";
      row.save.disabled = d.busy();
    }
    if (v.keychain_error) keyRows.get("anthropic")!.msg.textContent = v.keychain_error;
    place(apiList, v.links.filter((l) => l.kind === "api").map((l) => linkRow(l, l.keyed ? `${l.url} (키 저장됨)` : l.url)));
  }

  interface KeyRow {
    root: HTMLElement;
    state: HTMLElement;
    input: HTMLInputElement;
    save: HTMLButtonElement;
    del: HTMLButtonElement;
    msg: HTMLElement;
  }

  function secret(label: string): HTMLInputElement {
    return el("input", { type: "password", autocomplete: "off", spellcheck: "false", "aria-label": label }) as HTMLInputElement;
  }

  function keyRow(k: backend.ProviderKey): KeyRow {
    const state = el("p", { class: "setup-state" });
    const input = secret(`${k.name} API 키`);
    const save = el("button", { type: "submit", class: "primary" }, "저장") as HTMLButtonElement;
    const f = el("form", { class: "setup-row" }, input, save) as HTMLFormElement;
    const del = el("button", { type: "button" }, "키 지우기") as HTMLButtonElement;
    const said = el("p", { class: "setup-msg", "aria-live": "polite" });
    const root = el("div", { class: "setup-key", "data-provider": k.provider }, el("h3", {}, k.name), state, f, del, said);
    f.addEventListener("submit", (e) => {
      e.preventDefault();
      const key = input.value;
      input.value = ""; // 화면에 남기지 않는다
      if (!key.trim()) return void (said.textContent = "키를 넣어 주세요.");
      said.textContent = `${k.name}에 확인하는 중…`;
      void d.run(async () => {
        try {
          const r = await backend.saveKey(k.provider, key);
          said.textContent = r.note ?? "확인하고 저장했습니다. 위의 \u201c지금 쓰는 모델\u201d에서 고를 수 있습니다.";
          d.set(await backend.setupView());
          void load();
        } catch (err) {
          said.textContent = String(err);
        }
      });
    });
    del.addEventListener("click", async () => {
      await d.run(async () => {
        try {
          d.set(await backend.deleteKey(k.provider));
          said.textContent = "키를 지웠습니다.";
          void load();
        } catch (err) {
          said.textContent = String(err);
        }
      });
      if (del.hidden) input.focus(); // 누른 단추가 사라지면 초점도 사라져 Esc가 듣지 않는다
    });
    return { root, state, input, save, del, msg: said };
  }

  /** "다른 CLI 추가", "다른 API 추가" */
  function form(kind: "cli" | "api") {
    const text = (label: string, placeholder: string) =>
      el("input", { type: "text", "aria-label": label, placeholder, spellcheck: "false", autocapitalize: "off" }) as HTMLInputElement;
    const name = text("이름", kind === "cli" ? "예: 내 AI" : "예: OpenRouter");
    const url = text("주소", "https://…/v1");
    const key = secret("API 키");
    key.placeholder = "없으면 비워 두세요";
    const model = text("모델 이름", "비워 두면 목록을 받아 옵니다");
    const run = text("실행할 명령", "예: llm -m qwen3");
    const hint = el("p", { class: "muted" });
    const save = el("button", { type: "submit", class: "primary" }, "추가") as HTMLButtonElement;
    const said = el("p", { class: "setup-msg", "aria-live": "polite" });
    const line = (label: string, input: HTMLElement) => el("label", { class: "ai-line" }, el("span", {}, label), input);
    const presets = PRESETS.map((p) => {
      const b = el("button", { type: "button" }, p.name) as HTMLButtonElement;
      b.addEventListener("click", () => {
        name.value = p.name;
        url.value = p.url;
        hint.textContent = p.hint;
        (p.url.startsWith("http:") ? save : key).focus();
      });
      return b;
    });
    const f = el(
      "form",
      { class: "ai-form" },
      ...(kind === "cli"
        ? [
            el(
              "p",
              {},
              "글을 표준 입력으로 받아 답을 출력하는 명령이면 무엇이든 됩니다. 글을 인자로 받는 명령이면 그 자리에 {prompt}라고 적으세요.",
            ),
            line("이름", name),
            line("명령", run),
            el(
              "p",
              { class: "muted" },
              "직접 추가한 명령이 파일을 고치거나 다른 명령을 실행하는 것은 여백이 막을 수 없습니다. 답만 하는 명령인지 확인하고 추가하세요.",
            ),
          ]
        : [
            el("p", {}, "OpenAI와 같은 방식(/chat/completions)을 쓰는 곳이면 무엇이든 됩니다."),
            el("div", { class: "setup-row" }, el("span", {}, "자주 쓰는 곳"), ...presets),
            line("이름", name),
            line("주소", url),
            line("API 키", key),
            line("모델 이름", model),
            hint,
          ]),
      save,
    ) as HTMLFormElement;
    const root = el(
      "details",
      { class: "ai-add", "data-add": kind },
      el("summary", {}, kind === "cli" ? "다른 CLI 추가" : "다른 API 추가"),
      f,
      said,
    ) as HTMLDetailsElement;
    f.addEventListener("submit", (e) => {
      e.preventDefault();
      const secretKey = key.value;
      key.value = "";
      said.textContent = "확인하는 중…";
      void d.run(async () => {
        try {
          const r = await backend.addAi({ name: name.value, kind, url: url.value, model: model.value, command: run.value }, secretKey);
          d.set(await backend.setupView());
          for (const i of [name, url, model, run]) i.value = "";
          hint.textContent = "";
          said.textContent = r.note ?? "추가했습니다. 위 목록에서 \u201c이 AI로 쓰기\u201d를 누르세요.";
          await load();
        } catch (err) {
          said.textContent = String(err) + (secretKey ? " 키는 지웠으니 다시 넣어 주세요." : "");
        }
      });
    });
    return {
      root,
      draw: () => (save.disabled = d.busy()),
      clear: () => {
        root.open = false;
        said.textContent = "";
      },
    };
  }

  const save = (models: backend.Models, done = "저장했습니다.") =>
    d.run(async () => {
      firstTime = false; // 한 번 고른 뒤에는 저절로 고르지 않는다
      try {
        d.set(await backend.saveModels(models));
        msg.textContent = done;
      } catch (err) {
        msg.textContent = String(err);
      }
    });
  const useAll = (id: string, done?: string) => save({ ...d.view()!.models, chat: id, auto: id, make: id }, done);

  main.addEventListener("change", () => {
    if (main.value) void useAll(main.value);
  });
  for (const sel of selects)
    sel.addEventListener("change", () => {
      // run이 먼저 다시 그리면 고른 값이 지워진다. 그 전에 읽는다
      const v = d.view();
      if (v) void save({ ...v.models, [sel.dataset.role as Role]: sel.value });
    });
  // 키가 없는 역할만 바꾼다. 쓸 수 있는 것으로 고른 역할은 그대로 둔다
  needGo.addEventListener("click", async () => {
    const id = fetched?.choices.find((c) => provider(c.id) === usable()?.id)?.id;
    const v = d.view();
    if (!id || !v) return;
    const models = { ...v.models };
    for (const r of lacking()) models[r] = id;
    await save(models);
    if (need.hidden) main.focus();
  });

  let checking = false;
  check.addEventListener("click", async () => {
    const v = d.view();
    if (!v || checking) return;
    checking = true;
    check.disabled = true;
    msg.textContent = "짧은 질문을 하나 보내 보는 중…";
    const model = v.models.chat;
    let said: string;
    try {
      said = await backend.checkAi(model);
    } catch (e) {
      said = String(e);
    }
    checking = false;
    // 기다리는 사이 다른 모델을 골랐으면 그 답이 아니다
    if (d.view()?.models.chat === model) msg.textContent = said;
    d.draw();
  });

  /** 회사와 CLI에 물어본다. 화면을 막지 않는다 */
  async function load(connected?: string) {
    // 터미널에서 끝난 것은 놓치지 않게 앞의 물음이 끝난 뒤 다시 묻는다
    while (loading && connected) await new Promise((r) => setTimeout(r, 200));
    if (loading) return;
    loading = true;
    d.draw();
    try {
      fetched = await backend.modelChoices();
      if (fetched.notes.length) msg.textContent = fetched.notes.join(" ");
    } catch (e) {
      msg.textContent = `AI 목록을 받지 못했습니다: ${e}`;
    }
    loading = false;
    checkedAt = Date.now();
    d.draw();
    await pickFirst(connected);
  }

  /**
   * 쓸 수 있는 키가 하나도 없는데 로그인된 CLI가 있으면 그것으로 골라 주고, 그렇게 말한다.
   * 첫 실행이거나, 방금 이 화면에서 눌러 연결한 것(`connected`)일 때만
   */
  async function pickFirst(connected?: string) {
    const v = d.view();
    const cli = connected ? fetched?.clis.find((c) => c.id === connected) : usable();
    if (connected && cli && usableCli(cli) && !using(cli.id)) tell(cli.id, "연결했습니다.");
    if (!(firstTime || connected) || !v || v.keychain_error || cli?.state !== "ready" || d.busy()) return;
    if (v.keys.some((k) => k.source !== "missing") || lacking().length !== WRITING.length) return;
    const id = fetched!.choices.find((c) => provider(c.id) === cli.id)?.id;
    const done = connected ? `${cli.name}를 연결했습니다. 이제 이 AI를 씁니다.` : `이 컴퓨터에 로그인된 ${cli.name}로 골라 두었습니다. 그대로 쓰면 됩니다.`;
    if (id) await useAll(id, done);
  }

  again.addEventListener("click", () => void load());
  // 터미널에서 설치하거나 로그인하고 돌아왔을 수 있다
  window.addEventListener("focus", () => {
    if (!root.isConnected || !root.offsetParent || Date.now() - checkedAt < 3000) return;
    if (fetched && fetched.clis.every((c) => c.state === "ready" || c.state === "installed")) return;
    void load();
  });

  return {
    root,
    draw,
    show(first: boolean) {
      waiting = null;
      firstTime = first;
      fetched = null;
      tabChosen = false;
      each.open = !WRITING.every((r) => d.view()!.models[r] === d.view()!.models.chat);
      msg.textContent = "";
      for (const r of keyRows.values()) r.msg.textContent = "";
      cliForm.clear();
      apiForm.clear();
      rows.clear();
      void load();
    },
  };
}
