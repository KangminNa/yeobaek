// 변환 화면(11-4): 형식을 고르면 앱이 바꾼 결과를 미리 보이고, 문장 변경 수와 점검 목록을 보인다.
// 미리보기는 스크립트와 이동을 막은 틀(sandbox)에만 넣는다. 이 화면의 글은 늘 textContent다.

import * as backend from "./backend";
import { chartPng } from "./chart-png";
import { el } from "./panel";
import { createPaperForm } from "./paper-form";

interface Hooks {
  sync: () => Promise<void>;
  /** 본문에 있는 도표 블록 */
  charts: () => backend.BlockView[];
  /** 지금 열린 글 */
  path: () => string;
  closed: () => void;
}

/** 점검의 첫 줄. 숫자로 보인다 */
export function auditText(a: backend.ConvertView["audit"]): string {
  return a.changed === 0 ? `문장 ${a.sentences}개 확인 · 문장 변경 0곳` : `문장 변경 ${a.changed}곳. 저장하거나 복사할 수 없습니다`;
}

/** 서식 있는 복사. 클립보드 권한 없이, 누른 때의 copy 이벤트에 담는다 */
function copy(plain: string, rich: string): boolean {
  let done = false;
  const put = (e: ClipboardEvent) => {
    e.preventDefault();
    e.stopImmediatePropagation();
    e.clipboardData?.setData("text/plain", plain);
    if (rich) e.clipboardData?.setData("text/html", rich);
    done = !!e.clipboardData;
  };
  // WebKit은 고른 글이 없으면 이 이벤트를 막아야 복사를 받아 준다
  const allow = (e: Event) => e.preventDefault();
  document.addEventListener("beforecopy", allow, true);
  document.addEventListener("copy", put, true);
  try {
    return document.execCommand("copy") && done;
  } finally {
    document.removeEventListener("copy", put, true);
    document.removeEventListener("beforecopy", allow, true);
  }
}

export function createConvert(root: HTMLElement, h: Hooks) {
  const title = el("input", { type: "text", "aria-label": "글 제목", maxlength: "200" }) as HTMLInputElement;
  const format = (value: backend.ConvertFormat, name: string) => {
    const input = el("input", { type: "radio", name: "convert-format", value }) as HTMLInputElement;
    return { input, label: el("label", {}, input, ` ${name}`) };
  };
  const formats = [format("html", "블로그(HTML)"), format("markdown", "블로그(마크다운)"), format("pdf", "PDF"), format("docx", "Word"), format("kcc", "KCC"), format("ieee", "IEEE"), format("acm", "ACM")];
  const audit = el("p", { class: "convert-audit", "aria-live": "polite" });
  const lists = el("div", { class: "convert-lists" });
  const frame = el("iframe", { class: "convert-preview", sandbox: "", title: "변환 미리보기" }) as HTMLIFrameElement;
  /** 틀은 화면을 연 동안만 있다 */
  const holder = el("div", {});
  const rich = el("button", { type: "button", class: "primary" }, "서식째 복사") as HTMLButtonElement;
  const raw = el("button", { type: "button" }) as HTMLButtonElement;
  const save = el("button", { type: "button" }, "파일로 저장") as HTMLButtonElement;
  const close = el("button", { type: "button" }, "닫기") as HTMLButtonElement;
  const msg = el("p", { class: "setup-msg", "aria-live": "polite" });
  const paper = createPaperForm(() => {
    paperDirty = true;
    later();
  });
  root.replaceChildren(
    el(
      "div",
      { class: "setup-page convert-page" },
      el("h1", { id: "convert-title" }, "변환"),
      el("p", { class: "muted" }, "형식만 바꿉니다. 문장은 바꾸지 않고, 모델을 부르거나 밖으로 보내지 않습니다."),
      el("label", {}, "글 제목", title),
      el("div", { class: "convert-formats", role: "radiogroup", "aria-label": "형식" }, ...formats.map((f) => f.label)),
      paper.root,
      audit,
      lists,
      holder,
      el("div", { class: "convert-actions" }, rich, raw, save),
      msg,
      el("div", { class: "setup-foot" }, close),
    ),
  );
  root.hidden = true;

  let view: backend.ConvertView | null = null;
  let charts: Record<number, string> = {};
  /** 늦게 온 답을 가린다 */
  let turn = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** 화면의 칸이 어느 글의 것인가. 불러오기 전에는 없다: 앞 글의 저자를 새 글에 쓰지 않는다 */
  let loaded: string | null = null;
  let paperDirty = false;
  const PAPERS = ["kcc", "ieee", "acm"];
  /** 학회 형식일 때만 저자 정보를 보낸다 */
  const info = () => (PAPERS.includes(chosen()) ? paper.value() : null);
  const chosen = () => formats.find((f) => f.input.checked)!.input.value as backend.ConvertFormat;

  function lock() {
    const ok = !!view && view.audit.changed === 0;
    rich.disabled = raw.disabled = save.disabled = !ok;
    const f = chosen();
    rich.hidden = f !== "html";
    raw.hidden = f !== "html" && f !== "markdown";
    paper.root.hidden = !PAPERS.includes(f);
    raw.textContent = f === "html" ? "HTML 복사" : "마크다운 복사";
    save.classList.toggle("primary", raw.hidden);
  }

  function load(path: string | null) {
    loaded = path;
    paperDirty = false;
    title.readOnly = path === null;
    paper.root.inert = path === null;
  }

  /** 고친 저자 정보를 남긴다 */
  async function keep() {
    if (!paperDirty || loaded === null) return;
    paperDirty = false;
    try {
      await backend.savePaperInfo(paper.value(), loaded);
    } catch (err) {
      paperDirty = true;
      msg.textContent = `저자 정보를 저장하지 못했습니다: ${err}`;
    }
  }

  function draw(v: backend.ConvertView) {
    view = v;
    audit.textContent = auditText(v.audit);
    const list = (name: string, items: string[]) => (items.length ? [el("h3", {}, name), el("ul", {}, ...items.map((i) => el("li", {}, i)))] : []);
    lists.replaceChildren(
      ...list("달라진 곳", v.audit.examples),
      ...list("채워야 할 빈칸", v.blanks),
      ...list("바꾸는 것", v.changes),
      ...list("내보내기 전 확인", v.before),
    );
    frame.srcdoc = v.preview;
    lock();
  }

  async function refresh() {
    const path = loaded;
    if (path === null) return;
    void keep();
    const mine = ++turn;
    view = null;
    lock();
    // PDF는 조판에 몇 초 걸릴 수 있다
    const wait = setTimeout(() => {
      if (mine === turn) audit.textContent = "바꾸는 중…";
    }, 400);
    try {
      const v = await backend.convertDoc(chosen(), title.value, charts, info(), false, path);
      if (mine === turn) draw(v);
    } catch (err) {
      if (mine !== turn) return;
      audit.textContent = "";
      lists.replaceChildren();
      frame.srcdoc = "";
      msg.textContent = `바꾸지 못했습니다: ${err}`;
    } finally {
      clearTimeout(wait);
    }
  }

  /** 칸을 고쳤다: 앞의 값으로 만든 것을 복사하거나 저장하지 않게 잠그고, 멈추면 다시 만든다 */
  function later() {
    turn++;
    view = null;
    lock();
    clearTimeout(timer);
    timer = setTimeout(() => void refresh(), 300);
  }
  title.addEventListener("input", later);
  for (const f of formats)
    f.input.addEventListener("change", () => {
      if (loaded === null) return lock(); // 다 불러오면 고른 형식으로 만든다
      msg.textContent = "";
      clearTimeout(timer);
      void refresh();
    });
  rich.addEventListener("click", () => {
    if (!view) return;
    msg.textContent = copy(view.plain, view.rich) ? "복사했습니다. 블로그 편집기에 붙여 넣으세요. 제목은 따로 적습니다." : "복사하지 못했습니다. 파일로 저장해 주세요.";
  });
  raw.addEventListener("click", () => {
    if (!view) return;
    msg.textContent = copy(view.source, "") ? "복사했습니다. 그림은 파일로 저장한 폴더에 있습니다." : "복사하지 못했습니다. 파일로 저장해 주세요.";
  });
  save.addEventListener("click", async () => {
    if (!view || loaded === null) return;
    const mine = turn;
    save.disabled = true;
    try {
      const v = await backend.convertDoc(chosen(), title.value, charts, info(), true, loaded);
      if (mine === turn) msg.textContent = `저장했습니다: ${v.saved}`;
    } catch (err) {
      if (mine === turn) msg.textContent = String(err);
    } finally {
      lock();
    }
  });

  function hide() {
    if (root.hidden) return;
    void keep(); // 막 고친 저자 정보
    load(null);
    turn++;
    clearTimeout(timer);
    view = null;
    holder.replaceChildren();
    root.hidden = true;
    h.closed();
  }
  close.addEventListener("click", hide);
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.isComposing && e.keyCode !== 229 && !root.hidden) hide();
  });

  load(null);
  return {
    keep,
    close: hide,
    async show() {
      const mine = ++turn;
      load(null);
      view = null;
      msg.textContent = "";
      audit.textContent = "바꾸는 중…";
      lists.replaceChildren();
      frame.srcdoc = "";
      holder.replaceChildren(frame);
      if (!formats.some((f) => f.input.checked)) formats[0].input.checked = true;
      lock();
      root.hidden = false;
      title.focus();
      charts = {};
      try {
        await h.sync();
        const path = h.path();
        const start = await backend.convertStart(path);
        const made: Record<number, string> = {};
        for (const b of h.charts()) {
          // 하나가 안 되어도 나머지는 바꾼다. 빠진 도표는 앱이 빈칸으로 알린다
          const png = await chartPng(b.data!).catch(() => null);
          if (png) made[b.id] = png;
        }
        if (mine !== turn) return;
        title.value = start.title;
        paper.set(start.paper);
        charts = made;
        load(path);
        await refresh();
      } catch (err) {
        if (mine === turn) {
          audit.textContent = "";
          msg.textContent = `바꾸지 못했습니다: ${err}`;
        }
      }
    },
  };
}
