// 첫 실행(과 설정) 화면: 모델 연결 → 서재 → 지난 대화 가져오기(선택) → 첫 글.
//
// 한 쪽에 네 칸을 차례로 둔다. 칸마다 바로 저장하고 결과를 그 칸 아래 한 줄로 알린다.
// 키는 저장 버튼을 누를 때 한 번 앱으로 건너가 키체인에 들어가고, 입력칸은 곧바로 비운다. 키는 화면으로 돌아오지 않는다.
// 서재를 고르기 전에는 닫을 수 없다(글이 쌓일 곳이 없다). 글은 늘 textContent로 넣는다.

import * as backend from "./backend";
import { applyEditor, DEFAULT_EDITOR, EDITOR_LIMITS, FONT_PRESETS, normalize } from "./editor-style";
import { el } from "./panel";

export interface SetupDeps {
  /** 글을 만들었거나 열 글이 있다 */
  openPath: (path: string) => Promise<void>;
  /** 화면을 닫았다(서재가 정해졌다) */
  closed: () => void;
}

const ROLES: [keyof backend.Models, string, string][] = [
  ["chat", "대화", "묻고 답할 때"],
  ["auto", "자동 수집", "쓰는 동안 자료를 모으고, 켜 두었으면 저절로 추천할 때(하루 한도 안에서)"],
  ["make", "써줘", "써줘, 블록, 누른 추천 글을 쓸 때"],
  ["photo", "사진", "/사진 블록의 그림을 만들 때(그림 모델. 키를 넣은 회사의 목록에서)"],
];

/** 설정 파일에 읽지 못한 줄이 있을 때 할 말. 자료원은 꺼 둔 것이 켜지지 않게 앱이 모두 끈다 */
export const configTrouble = (why: string) =>
  `${why.replace(/\.$/, "")}. 그동안 자료원은 모두 꺼 둡니다. 파일을 고친 뒤 여백을 다시 켜 주세요.`;

export function createSetup(root: HTMLElement, d: SetupDeps) {
  let v: backend.SetupView | null = null;
  let busy = false;

  const heading = el("h1", { id: "setup-title", tabindex: "-1" });
  const lead = el("p", { class: "muted" });
  /** 설정 파일에 읽지 못한 줄이 있다: 어디가 틀렸고 어떻게 돌아오는지 */
  const broken = el("p", { class: "setup-broken", role: "alert" });

  // 1. 모델 연결: 고른 모델의 키가 없으면 맨 위에서 알리고, Claude Code가 있으면 한 번에 바꾼다
  const needText = el("p", { "aria-live": "polite" });
  const needGo = el("button", { type: "button", class: "primary" }, "Claude Code로 바꾸기") as HTMLButtonElement;
  const need = el("div", { class: "setup-need" }, needText, needGo);
  // 회사마다 키 칸 하나(처음 그릴 때 만든다)
  // Claude Code로 쓰면 필요 없으니 접어 둔다. 키 말고는 길이 없을 때만 한 번 저절로 편다
  const keySummary = el("summary", {});
  const keyBox = el("details", { class: "setup-keys" }, keySummary) as HTMLDetailsElement;
  let keysOffered = false;
  const keyRows = new Map<string, KeyRow>();
  /** 회사에서 받은 목록까지 더한 모델(늦게 온다) */
  let fetched: backend.Choice[] | null = null;
  let fetchedImages: backend.Choice[] | null = null;
  const selects = ROLES.map(([role]) => el("select", { "data-role": role }) as HTMLSelectElement);
  /** 역할마다: 고른 모델의 키가 없다는 말(있으면 비어 있다) */
  const noKeys = ROLES.map(([role]) => el("span", { class: "setup-nokey", id: `setup-nokey-${role}` }));
  selects.forEach((s, i) => s.setAttribute("aria-describedby", noKeys[i].id));
  const roles = el(
    "dl",
    { class: "setup-roles" },
    ...ROLES.flatMap(([, name, hint], i) => [
      el("dt", {}, name),
      el("dd", {}, selects[i], noKeys[i], el("span", { class: "muted" }, hint)),
    ]),
  );
  const modelMsg = el("p", { class: "setup-msg", "aria-live": "polite" });

  // 2. 서재
  const libPath = el("code", { class: "setup-path" });
  const libHere = el("button", { type: "button", class: "primary" }, "이 폴더로") as HTMLButtonElement;
  const libPick = el("button", { type: "button" }, "다른 폴더…") as HTMLButtonElement;
  const libMsg = el("p", { class: "setup-msg", "aria-live": "polite" });
  /** 아직 쓰지 않는 후보(지금은 늘 null: 고르면 바로 검사한다) */
  let libCandidate: string | null = null;

  // 3. 지난 대화
  const sessState = el("p", { class: "setup-state" });
  const sessGo = el("button", { type: "button" }, "가져오기") as HTMLButtonElement;
  const sessDel = el("button", { type: "button", class: "link" }) as HTMLButtonElement;
  const sessMsg = el("p", { class: "setup-msg", "aria-live": "polite" });
  /** 지우기는 두 번 눌러야 한다. 무엇이 지워지는지 읽고 누르게 한다 */
  let sessSure = false;

  // 4. 글씨: 움직이는 동안 바로 보이고, 손을 떼면 저장한다
  let typeSaved: backend.Editor = { ...DEFAULT_EDITOR };
  const fontSel = el(
    "select",
    { "aria-label": "글꼴" },
    ...Object.entries(FONT_PRESETS).map(([id, f]) => el("option", { value: id }, f.label)),
    el("option", { value: "custom" }, "직접 적기"),
  ) as HTMLSelectElement;
  const fontName = el("input", {
    type: "text",
    placeholder: "설치된 글꼴 이름(예: Pretendard)",
    "aria-label": "글꼴 이름",
    maxlength: "60",
  }) as HTMLInputElement;
  const slider = (key: "size" | "line_height" | "width", label: string) => {
    const [lo, hi, step] = EDITOR_LIMITS[key];
    const input = el("input", {
      type: "range",
      min: String(lo),
      max: String(hi),
      step: String(step),
      "data-key": key,
      "aria-label": label,
    }) as HTMLInputElement;
    const out = el("output", {});
    return { key, label, input, out };
  };
  const sliders = [slider("size", "글자 크기"), slider("line_height", "줄 간격"), slider("width", "글 폭")];
  const typeReset = el("button", { type: "button" }, "기본값으로") as HTMLButtonElement;
  const typeMsg = el("p", { class: "setup-msg", "aria-live": "polite" });
  const typeBox = el(
    "div",
    { class: "setup-type" },
    el("span", {}, "글꼴"),
    el("div", { class: "setup-font" }, fontSel, fontName),
    ...sliders.flatMap((sl) => [el("span", {}, sl.label), sl.input, sl.out]),
  );
  const sample = el(
    "p",
    { class: "setup-sample" },
    "여백은 쓰는 동안 옆에서 자료를 모읍니다. The quick brown fox jumps over the lazy dog. 0123456789",
  );

  // 5. 첫 글
  const titleInput = el("input", { type: "text", placeholder: "글 제목", "aria-label": "새 글 제목" }) as HTMLInputElement;
  const titleGo = el("button", { type: "submit", class: "primary" }, "만들고 쓰기") as HTMLButtonElement;
  const titleForm = el("form", { class: "setup-row" }, titleInput, titleGo) as HTMLFormElement;
  const titleMsg = el("p", { class: "setup-msg", "aria-live": "polite" });

  const close = el("button", { type: "button" }, "닫기") as HTMLButtonElement;

  const section = (n: string, title: string, ...body: HTMLElement[]) =>
    el("section", { class: "setup-step" }, el("h2", {}, el("span", { class: "step" }, n), title), ...body);

  root.replaceChildren(
    el(
      "div",
      { class: "setup-page" },
      heading,
      lead,
      broken,
      section(
        "1",
        "모델 연결",
        need,
        keyBox,
        el(
          "p",
          { class: "muted" },
          "Claude Code를 설치하고 로그인해 두었다면 키 없이 \u201cClaude Code\u201d 모델을 고를 수 있습니다. 여백은 그 로그인 정보를 읽지 않고, 웹 검색 말고는 아무 도구도 쓰지 못하게 해서 부릅니다.",
        ),
        el("p", { class: "muted" }, "역할마다 쓸 모델"),
        roles,
        modelMsg,
      ),
      section(
        "2",
        "서재",
        el(
          "p",
          { class: "muted" },
          "글과 자료가 쌓일 폴더 하나입니다. 이 컴퓨터의 디스크에 있어야 합니다. 동기화 폴더(iCloud, Dropbox 등)와 네트워크 드라이브는 고를 수 없습니다.",
        ),
        el("div", { class: "setup-row" }, libPath, libHere, libPick),
        libMsg,
      ),
      section("3", "지난 대화 가져오기 (선택)", sessState, el("div", { class: "setup-row" }, sessGo, sessDel), sessMsg),
      section(
        "4",
        "글씨",
        el("p", { class: "muted" }, "쓰는 화면의 글꼴, 크기, 줄 간격, 폭입니다. 패널과 내보낼 글의 글꼴은 바뀌지 않습니다."),
        typeBox,
        sample,
        el("div", { class: "setup-row" }, typeReset),
        typeMsg,
      ),
      section("5", "첫 글", titleForm, titleMsg),
      el("div", { class: "setup-foot" }, close),
    ),
  );
  root.hidden = true;

  function draw() {
    if (!v) return;
    const lost = v.first_run && !!v.config_error;
    broken.hidden = !v.config_error;
    broken.textContent = v.config_error ? configTrouble(v.config_error) : "";
    heading.textContent = lost ? "설정을 읽지 못했습니다" : v.first_run ? "여백 시작하기" : "설정";
    lead.textContent = lost
      ? "아래를 다시 정하지 않아도 됩니다. 글과 자료는 그대로 있고, 설정 파일을 고치면 돌아옵니다."
      : v.first_run
      ? "처음 한 번만 정합니다. 나중에 위의 \u201c설정\u201d에서 바꿀 수 있습니다."
      : "모델, 키, 서재, 지난 대화 가져오기, 글씨를 바꿉니다.";

    for (const k of v.keys) {
      let row = keyRows.get(k.provider);
      if (!row) {
        row = keyRow(k);
        keyRows.set(k.provider, row);
        keyBox.append(row.root);
      }
      row.state.textContent = keyText(k);
      row.state.classList.toggle("ok", k.source !== "missing");
      row.del.hidden = k.source !== "keychain";
      row.save.disabled = busy;
    }
    const have = v.keys.filter((k) => k.source !== "missing").map((k) => k.name);
    keySummary.textContent = `다른 AI 쓰기: API 키(${v.keys.map((k) => k.name).join(", ")})${have.length ? ` · 키 있음: ${have.join(", ")}` : ""}`;
    if (v.keychain_error) offerKeys();
    if (v.keychain_error) keyRows.get("anthropic")!.msg.textContent = v.keychain_error;

    const all = [...(fetched ?? v.choices)];
    for (const c of v.choices) if (!all.some((a) => a.id === c.id)) all.push(c);
    // 사진은 그림 모델만, 고르지 않아도 된다
    const images = [{ id: "", label: "고르지 않음" }, ...(fetchedImages ?? v.images)];
    for (const c of v.images) if (!images.some((a) => a.id === c.id)) images.push(c);
    ROLES.forEach(([role], i) => {
      const sel = selects[i];
      sel.replaceChildren(
        ...(role === "photo" ? images : all).map((c) => {
          const o = el("option", { value: c.id }, c.label) as HTMLOptionElement;
          o.selected = c.id === v!.models[role];
          return o;
        }),
      );
      sel.disabled = busy;
      const k = lacks(role);
      noKeys[i].textContent = k ? `${k.name} API 키가 없어 쓸 수 없습니다` : "";
    });
    drawNeed();

    const lib = v.library ?? libCandidate ?? v.default_library;
    libPath.textContent = lib ?? "폴더를 골라 주세요";
    libHere.hidden = !!v.library && libCandidate === null;
    libHere.disabled = busy || !lib;
    libPick.disabled = busy;
    if (v.library && libCandidate === null) libMsg.textContent = "이 폴더를 서재로 씁니다.";

    const s = v.sessions;
    sessState.textContent = s.enabled
      ? `가져오기가 켜져 있습니다. ${s.imported_turns === undefined ? "서재를 훑는 중이라 가져온 말은 잠시 뒤에 셉니다." : `가져온 말 ${s.imported_turns.toLocaleString("ko-KR")}개.`} 앱을 열 때 새 대화를 더 가져옵니다. 맞는 구절은 묻거나 추천받기를 누를 때 AI에 가고, 저절로 도는 추천과 검토에는 가지 않습니다.`
      : s.found === 0
        ? "이 컴퓨터에서 Claude Code 대화를 찾지 못했습니다. 건너뛰어도 됩니다."
        : `Claude Code 대화 ${s.found}개(이 컴퓨터의 모든 프로젝트 ${s.projects}개)를 찾았습니다. 가져오면 예전 대화 맥락을 여백에서 쓸 수 있습니다. 내 말과 모델의 말을 나눠 서재의 세션 폴더에 사본을 두고, 키·토큰·비밀번호처럼 보이는 글은 지우지만 놓칠 수 있습니다. 원래 파일은 읽기만 합니다.`;
    sessGo.textContent = s.enabled ? "새 대화 가져오기" : "가져오기";
    sessGo.disabled = busy || !v.library || s.found === 0;
    sessDel.hidden = !s.enabled && !s.imported_turns;
    // 다시 가져올 수 없는 대화가 있는지 세기 전에는 지우지 못하게 한다
    sessDel.disabled = busy || s.only_copies === undefined;
    sessDel.textContent = sessSure ? "정말 지우기" : "끄고 가져온 대화 지우기";
    if (!v.library && s.found > 0) sessMsg.textContent = "서재를 먼저 골라 주세요.";

    titleInput.disabled = titleGo.disabled = busy || !v.library;
    close.disabled = !v.library;
    void recount();
  }

  let counting = false;
  /** 서재가 바빠 세지 못했으면 끝날 때까지 가끔 다시 묻는다 */
  async function recount() {
    if (counting) return;
    counting = true;
    while (!root.hidden && v && v.sessions.imported_turns === undefined) {
      await new Promise((r) => setTimeout(r, 2000));
      if (busy || root.hidden) continue;
      const got = await backend.setupView().catch(() => null);
      if (!got || busy || root.hidden) continue;
      v.sessions = got.sessions;
      draw();
    }
    counting = false;
  }

  /** 이 역할로 고른 모델의 회사 키가 없으면 그 회사. Claude Code와 고르지 않은 사진은 키가 필요 없다 */
  function lacks(role: keyof backend.Models): backend.ProviderKey | undefined {
    const provider = v!.models[role].split("/")[0];
    return v!.keys.find((k) => k.provider === provider && k.source === "missing");
  }

  /** 키가 없어 못 쓰는 글 역할(사진은 Claude Code로 바꿀 수 없어 뺀다) */
  const lacking = () => ROLES.filter(([role]) => role !== "photo" && lacks(role));

  /** 목록에 있는 첫 Claude Code(로그인한 계정의 기본 모델). 목록이 아직 안 왔으면 없다 */
  const claudeCode = () => fetched?.find((c) => c.id.startsWith("claude-code/"));

  function offerKeys() {
    if (!keysOffered) keyBox.open = true;
    keysOffered = true;
  }

  function drawNeed() {
    const names = lacking().map(([, name]) => name);
    need.hidden = !names.length || !fetched; // Claude Code가 있는지 알고 나서 말한다
    if (need.hidden) return;
    const cli = claudeCode();
    needText.textContent =
      `${names.join(", ")}에 고른 모델은 API 키가 없어 쓸 수 없습니다. ` +
      (cli
        ? "키 없이 쓰려면 이 컴퓨터에 로그인해 둔 Claude Code로 바꾸세요."
        : "아래 \u201c다른 AI 쓰기\u201d에 키를 넣거나, Claude Code를 설치하고 로그인한 뒤 이 화면을 다시 열어 주세요(지금은 이 컴퓨터에서 찾지 못했습니다).");
    needGo.hidden = !cli;
    if (!cli) offerKeys();
    needGo.disabled = busy;
  }

  async function run(f: () => Promise<void>) {
    if (busy) return;
    busy = true;
    draw();
    try {
      await f();
    } finally {
      busy = false;
      draw();
    }
  }

  interface KeyRow {
    root: HTMLElement;
    state: HTMLElement;
    input: HTMLInputElement;
    save: HTMLButtonElement;
    del: HTMLButtonElement;
    msg: HTMLElement;
  }

  function keyText(k: backend.ProviderKey): string {
    if (k.source === "keychain") return `키체인에 ${k.name} API 키가 있습니다. 새 키를 넣으면 바꿉니다.`;
    if (k.source === "environment")
      return "이 컴퓨터의 환경 변수에 있는 키를 씁니다. 여기에 넣으면 키체인의 키를 먼저 씁니다.";
    return k.provider === "anthropic"
      ? "Anthropic 모델을 쓰려면 키를 넣어 주세요(선택). 이 컴퓨터의 키체인에만 저장하고, 설정 파일이나 기록에는 남기지 않습니다."
      : `${k.name} 모델을 쓰려면 키를 넣어 주세요(선택). 키체인에만 저장합니다.`;
  }

  function keyRow(k: backend.ProviderKey): KeyRow {
    const state = el("p", { class: "setup-state" });
    const input = el("input", {
      type: "password",
      autocomplete: "off",
      spellcheck: "false",
      placeholder: k.placeholder === "…" ? "API 키" : k.placeholder,
      "aria-label": `${k.name} API 키`,
    }) as HTMLInputElement;
    const save = el("button", { type: "submit", class: "primary" }, "키체인에 저장") as HTMLButtonElement;
    const form = el("form", { class: "setup-row" }, input, save) as HTMLFormElement;
    const del = el("button", { type: "button", class: "link" }, "키체인에서 지우기") as HTMLButtonElement;
    const msg = el("p", { class: "setup-msg", "aria-live": "polite" });
    const root = el("div", { class: "setup-key", "data-provider": k.provider }, el("h3", {}, k.name), state, form, del, msg);

    form.addEventListener("submit", (e) => {
      e.preventDefault();
      const key = input.value;
      input.value = ""; // 화면에 남기지 않는다
      if (!key.trim()) {
        msg.textContent = "키를 넣어 주세요";
        return;
      }
      msg.textContent = `${k.name}에 확인하는 중…`;
      void run(async () => {
        try {
          const r = await backend.saveKey(k.provider, key);
          msg.textContent = r.note ?? "확인했습니다. 키체인에 저장했습니다.";
          v = await backend.setupView();
          void loadChoices();
        } catch (err) {
          msg.textContent = String(err);
        }
      });
    });

    del.addEventListener("click", async () => {
      await run(async () => {
        try {
          v = await backend.deleteKey(k.provider);
          msg.textContent = "키체인에서 지웠습니다.";
          void loadChoices();
        } catch (err) {
          msg.textContent = String(err);
        }
      });
      if (del.hidden) input.focus(); // 누른 단추가 사라지면 초점도 사라져 Esc가 듣지 않는다
    });
    return { root, state, input, save, del, msg };
  }

  /** 회사 목록을 받아 고르는 칸에 더한다. 화면을 막지 않는다 */
  async function loadChoices() {
    try {
      const r = await backend.modelChoices();
      fetched = r.choices;
      fetchedImages = r.images;
      modelMsg.textContent = r.notes.join(" ");
    } catch {
      fetched = null;
      fetchedImages = null;
    }
    if (!busy) draw();
  }

  const saveModels = (models: backend.Models) =>
    run(async () => {
      try {
        v = await backend.saveModels(models);
        modelMsg.textContent = "저장했습니다.";
      } catch (err) {
        modelMsg.textContent = String(err);
      }
    });

  for (const sel of selects)
    sel.addEventListener("change", () => {
      // run이 먼저 다시 그리면 고른 값이 지워진다. 그 전에 읽는다
      if (v) void saveModels({ ...v.models, [sel.dataset.role as keyof backend.Models]: sel.value });
    });

  // 키가 없는 역할만 바꾼다. 키가 있는 회사로 고른 역할은 그대로 둔다
  needGo.addEventListener("click", async () => {
    const cli = claudeCode();
    if (!v || !cli) return;
    const models = { ...v.models };
    for (const [role] of lacking()) models[role] = cli.id;
    await saveModels(models);
    if (need.hidden) selects[0].focus(); // 단추가 사라졌다. 바뀐 자리로
  });

  /** 글씨 칸을 값에 맞춘다(글꼴 이름 칸은 직접 적기일 때만) */
  function drawType(e: backend.Editor) {
    const custom = !FONT_PRESETS[e.font];
    fontSel.value = custom ? "custom" : e.font;
    fontName.hidden = !custom;
    if (custom && document.activeElement !== fontName) fontName.value = e.font;
    for (const sl of sliders) {
      sl.input.value = String(e[sl.key]);
      sl.out.textContent = label(sl.key, e[sl.key]);
    }
  }

  function label(key: "size" | "line_height" | "width", n: number): string {
    return key === "size" ? `${n}px` : key === "width" ? `${n}px` : n.toFixed(2);
  }

  /** 칸의 지금 값(아직 저장 전) */
  function typeNow(): backend.Editor {
    const font = fontSel.value === "custom" ? fontName.value.trim() : fontSel.value;
    const e = { ...typeSaved, font };
    for (const sl of sliders) e[sl.key] = Number(sl.input.value);
    return e;
  }

  /** 미리 보인다: 편집기와 보기 글 */
  function preview() {
    const e = typeNow();
    for (const sl of sliders) sl.out.textContent = label(sl.key, e[sl.key]);
    applyEditor(e.font ? e : { ...e, font: typeSaved.font });
  }

  async function saveType(e: backend.Editor) {
    typeMsg.textContent = "";
    try {
      typeSaved = normalize(await backend.saveEditor(e));
      typeMsg.textContent = "저장했습니다.";
    } catch (err) {
      // 거절되면 편집기는 저장된 값으로, 칸은 그대로 둔다(적은 이름을 고칠 수 있게)
      typeMsg.textContent = String(err);
      applyEditor(typeSaved);
      return;
    }
    applyEditor(typeSaved);
    drawType(typeSaved);
  }

  fontSel.addEventListener("change", () => {
    if (fontSel.value === "custom") {
      fontName.hidden = false;
      fontName.focus();
      return; // 이름을 적고 Enter나 칸을 떠나면 저장
    }
    fontName.hidden = true;
    preview();
    void saveType(typeNow());
  });
  fontName.addEventListener("input", preview);
  fontName.addEventListener("change", () => {
    if (fontName.value.trim()) void saveType(typeNow());
  });
  for (const sl of sliders) {
    sl.input.addEventListener("input", preview);
    sl.input.addEventListener("change", () => void saveType(typeNow()));
  }
  typeReset.addEventListener("click", () => void saveType({ ...DEFAULT_EDITOR }));

  async function chooseLibrary(path: string) {
    libMsg.textContent = "";
    try {
      v = await backend.chooseLibrary(path);
      libCandidate = null;
      libMsg.textContent = "이 폴더를 서재로 씁니다.";
      sessMsg.textContent = "";
    } catch (err) {
      // 거부한 폴더는 다시 고르지 않게 기본값으로 돌아간다
      libCandidate = null;
      libMsg.textContent = `${path}: ${err}`;
    }
  }

  libHere.addEventListener("click", () =>
    run(async () => {
      const p = libCandidate ?? v?.default_library;
      if (p) await chooseLibrary(p);
    }),
  );
  libPick.addEventListener("click", () =>
    run(async () => {
      const p = await backend.pickFolder(v?.library ?? null);
      if (p) await chooseLibrary(p);
    }),
  );

  sessGo.addEventListener("click", () =>
    run(async () => {
      sessMsg.textContent = "가져오는 중…";
      try {
        const r = await backend.importSessions();
        const parts = [`대화 ${r.sessions}개에서 말 ${r.turns.toLocaleString("ko-KR")}개를 가져왔습니다`];
        if (r.unchanged) parts.push(`${r.unchanged}개는 그대로라 건너뜀`);
        if (r.sessions) parts.push(r.redacted ? `비밀처럼 보이는 글 ${r.redacted}곳을 지움` : "지운 비밀 없음");
        if (r.failed.length) parts.push(`${r.failed.length}개는 읽지 못함`);
        sessMsg.textContent = parts.join(" · ") + ".";
        v = await backend.setupView();
      } catch (err) {
        sessMsg.textContent = String(err);
      }
    }),
  );

  sessDel.addEventListener("blur", () => {
    if (!sessSure || busy) return;
    sessSure = false;
    sessMsg.textContent = "";
    draw();
  });
  sessDel.addEventListener("click", async () => {
    if (busy) return;
    if (!sessSure) {
      sessSure = true;
      const lost = v!.sessions.only_copies;
      sessMsg.textContent =
        "가져온 대화를 서재의 사본과 찾기에서 모두 지우고, 앞으로 가져오지 않습니다. 원래 Claude Code 기록은 건드리지 않습니다. " +
        (lost ? `그 가운데 ${lost}개는 원래 기록이 이미 사라져 다시 가져올 수 없습니다. ` : "") +
        "이미 카드가 된 구절은 그 글에 남습니다.";
      draw();
      return;
    }
    await run(async () => {
      sessSure = false;
      sessMsg.textContent = "지우는 중…";
      try {
        const r = await backend.forgetSessions();
        const parts = [`가져오기를 끄고 대화 ${r.sessions}개(말 ${r.turns.toLocaleString("ko-KR")}개)를 지웠습니다.`];
        if (r.left.length)
          parts.push(`사본 ${r.left.length}개는 지우지 못했습니다. 서재의 "세션/claude-code" 폴더를 직접 지워 주세요.`);
        if (r.traces)
          parts.push("색인 파일을 정리하지 못해 글자 조각이 남았을 수 있습니다. 디스크 여유를 만든 뒤 가져오고 다시 지우면 없어집니다.");
        if (r.elsewhere)
          parts.push(
            `${r.elsewhere}개는 이 서재에 사본이 없었습니다. 서재를 옮긴 적이 있으면 예전 서재의 "세션/claude-code" 폴더도 지워 주세요.`,
          );
        sessMsg.textContent = parts.join(" ");
      } catch (err) {
        sessMsg.textContent = `다 지우지 못했습니다: ${err}`;
      }
      v = await backend.setupView().catch(() => v); // 못 지웠어도 가져오기는 꺼졌을 수 있다
    });
    if (sessDel.hidden) (sessGo.disabled ? close : sessGo).focus(); // 누른 단추가 사라지면 초점도 사라져 Esc가 듣지 않는다
  });

  titleForm.addEventListener("submit", (e) => {
    e.preventDefault();
    void run(async () => {
      try {
        const path = await backend.newDoc(titleInput.value);
        titleInput.value = "";
        titleMsg.textContent = "";
        hide();
        await d.openPath(path);
      } catch (err) {
        titleMsg.textContent = String(err);
      }
    });
  });

  function hide() {
    applyEditor(typeSaved); // 저장하지 않은 미리보기는 거둔다
    root.hidden = true;
    d.closed();
  }

  close.addEventListener("click", () => {
    if (v?.library) hide();
  });
  root.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.isComposing && e.keyCode !== 229 && v?.library) hide();
  });

  return {
    async show() {
      v = await backend.setupView();
      libCandidate = null;
      sessSure = false;
      typeSaved = normalize(v.editor);
      for (const m of [modelMsg, libMsg, sessMsg, titleMsg, typeMsg]) m.textContent = "";
      for (const r of keyRows.values()) r.msg.textContent = "";
      fetched = null;
      fetchedImages = null;
      keyBox.open = keysOffered = false;
      root.hidden = false;
      draw();
      drawType(typeSaved); // draw가 부르면 적는 중인 이름이 지워진다
      heading.focus();
      void loadChoices();
      return v;
    },
    isOpen: () => !root.hidden,
    /** 서재 폴더(열기 대화상자를 거기서 연다) */
    library: () => v?.library ?? null,
    hide,
  };
}
