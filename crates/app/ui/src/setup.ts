// 첫 실행(과 설정) 화면: AI 연결(connect.ts) → 글을 저장할 폴더 → 지난 대화 가져오기(선택) → 글꼴과 크기 → 새 글.
//
// 한 쪽에 차례로 둔다. 칸마다 바로 저장하고 결과를 그 칸 아래 한 줄로 알린다.
// 번호와 새 글 칸은 처음 켰을 때만 있다.
// 서재를 고르기 전에는 닫을 수 없다(글이 쌓일 곳이 없다). 글은 늘 textContent로 넣는다.

import * as backend from "./backend";
import { createConnect } from "./connect";
import { applyEditor, DEFAULT_EDITOR, EDITOR_LIMITS, FONT_PRESETS, normalize } from "./editor-style";
import { el } from "./panel";

export interface SetupDeps {
  /** 글을 만들었거나 열 글이 있다 */
  openPath: (path: string) => Promise<void>;
  /** 화면을 닫았다(서재가 정해졌다) */
  closed: () => void;
}

/** 설정 파일에 읽지 못한 줄이 있을 때 할 말. 자료 찾는 곳은 꺼 둔 것이 켜지지 않게 앱이 모두 끈다 */
export const configTrouble = (why: string) =>
  `${why.replace(/\.$/, "")}. 그동안 자료 찾는 곳은 모두 꺼 둡니다. 파일을 고친 뒤 여백을 다시 켜 주세요.`;

export function createSetup(root: HTMLElement, d: SetupDeps) {
  let v: backend.SetupView | null = null;
  let busy = false;
  /** 이 화면을 연 때가 첫 실행인가. 폴더를 고르자마자 제목이 "설정"으로 바뀌지 않게 여는 때에 정한다 */
  let firstTime = false;

  const heading = el("h1", { id: "setup-title", tabindex: "-1" });
  const lead = el("p", { class: "muted" });
  /** 설정 파일에 읽지 못한 줄이 있다: 어디가 틀렸고 어떻게 돌아오는지 */
  const broken = el("p", { class: "setup-broken", role: "alert" });

  // 1. AI 연결(connect.ts)
  const ai = createConnect({
    view: () => v,
    set: (next) => (v = next),
    busy: () => busy,
    run,
    draw: () => {
      if (!busy) draw();
    },
  });

  // 2. 서재
  const libPath = el("code", { class: "setup-path" });
  const libHere = el("button", { type: "button", class: "primary" }, "이 폴더 쓰기") as HTMLButtonElement;
  const libPick = el("button", { type: "button" }, "다른 폴더 고르기") as HTMLButtonElement;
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
    el("option", { value: "custom" }, "직접 입력"),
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

  const newDoc = section("5", "새 글", titleForm, titleMsg);

  root.replaceChildren(
    el(
      "div",
      { class: "setup-page" },
      heading,
      lead,
      broken,
      section("1", "AI 연결", ai.root),
      section(
        "2",
        "글을 저장할 폴더",
        el(
          "p",
          { class: "muted" },
          "글과 찾은 자료를 모두 이 폴더에 저장합니다. 이 폴더를 \u201c서재\u201d라고 부릅니다. iCloud나 Dropbox처럼 동기화되는 폴더와 네트워크 드라이브는 글이 망가질 수 있어 고를 수 없습니다.",
        ),
        el("div", { class: "setup-row" }, libPath, libHere, libPick),
        libMsg,
      ),
      section("3", "Claude Code 대화 가져오기 (선택)", sessState, el("div", { class: "setup-row" }, sessGo, sessDel), sessMsg),
      section(
        "4",
        "글꼴과 크기",
        el("p", { class: "muted" }, "글을 쓰는 화면에만 적용됩니다. 내보낸 글의 글꼴은 바뀌지 않습니다."),
        typeBox,
        sample,
        el("div", { class: "setup-row" }, typeReset),
        typeMsg,
      ),
      newDoc,
      el("div", { class: "setup-foot" }, close),
    ),
  );
  root.hidden = true;

  function draw() {
    if (!v) return;
    const lost = firstTime && !!v.config_error;
    broken.hidden = !v.config_error;
    broken.textContent = v.config_error ? configTrouble(v.config_error) : "";
    heading.textContent = lost ? "설정을 읽지 못했습니다" : firstTime ? "여백 시작하기" : "설정";
    lead.textContent = lost
      ? "아래를 다시 정하지 않아도 됩니다. 글과 자료는 그대로 있고, 설정 파일을 고치면 돌아옵니다."
      : firstTime
        ? "처음 한 번만 정하면 됩니다. 나중에 메뉴의 \u201c설정\u201d에서 바꿀 수 있습니다."
        : "";
    lead.hidden = !lead.textContent;
    root.classList.toggle("first", firstTime);
    newDoc.hidden = !firstTime;

    ai.draw();

    const lib = v.library ?? libCandidate ?? v.default_library;
    libPath.textContent = lib ?? "폴더를 골라 주세요";
    libHere.hidden = !!v.library && libCandidate === null;
    libHere.disabled = busy || !lib;
    libPick.disabled = busy;
    if (v.library && libCandidate === null) libMsg.textContent = "이 폴더에 저장합니다.";

    const s = v.sessions;
    sessState.textContent = s.enabled
      ? `가져오기가 켜져 있습니다. ${s.imported_turns === undefined ? "가져온 양은 서재를 다 읽은 뒤에 보여 드립니다." : `지금까지 ${s.imported_turns.toLocaleString("ko-KR")}개의 말을 가져왔습니다.`} 앱을 열 때마다 새 대화를 더 가져옵니다. 관련 있는 부분은 질문하거나 추천받기를 누를 때 AI에 보내고, 자동 추천과 검토에는 보내지 않습니다.`
      : s.found === 0
        ? "이 컴퓨터에서 Claude Code 대화를 찾지 못했습니다. 건너뛰어도 됩니다."
        : `Claude Code 대화 ${s.found}개(이 컴퓨터의 모든 프로젝트 ${s.projects}개)를 찾았습니다. 가져오면 예전에 나눈 이야기를 글에 쓸 수 있습니다. 서재에 사본을 만들고 원래 기록은 건드리지 않습니다. 키나 비밀번호처럼 보이는 글은 지우지만 놓치는 것이 있을 수 있습니다.`;
    sessGo.textContent = s.enabled ? "새 대화 가져오기" : "가져오기";
    sessGo.disabled = busy || !v.library || s.found === 0;
    sessDel.hidden = !s.enabled && !s.imported_turns;
    // 다시 가져올 수 없는 대화가 있는지 세기 전에는 지우지 못하게 한다
    sessDel.disabled = busy || s.only_copies === undefined;
    sessDel.textContent = sessSure ? "정말 지우기" : "끄고 가져온 대화 지우기";
    if (!v.library && s.found > 0) sessMsg.textContent = "글을 저장할 폴더를 먼저 골라 주세요.";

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
      libMsg.textContent = "이 폴더에 저장합니다.";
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
      firstTime = v.first_run;
      libCandidate = null;
      sessSure = false;
      typeSaved = normalize(v.editor);
      for (const m of [libMsg, sessMsg, titleMsg, typeMsg]) m.textContent = "";
      root.hidden = false;
      draw();
      drawType(typeSaved); // draw가 부르면 적는 중인 이름이 지워진다
      heading.focus();
      ai.show(firstTime);
      return v;
    },
    isOpen: () => !root.hidden,
    /** 서재 폴더(열기 대화상자를 거기서 연다) */
    library: () => v?.library ?? null,
    hide,
  };
}
