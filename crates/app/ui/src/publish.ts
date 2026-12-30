// 발행 화면: 내 GitHub 저장소에 글을 올려 내 글만 모이는 페이지를 만든다. 앱은 로그인을 받지 않고 컴퓨터의 git을 쓴다.
// 처음에는 저장소와 이름을 정하고, 다음부터는 올라갈 모습을 보고 누른다. 누를 때만 나간다.
// 미리보기는 스크립트와 이동을 막은 틀(sandbox)에만 넣는다. 이 화면의 글은 늘 textContent다.

import * as backend from "./backend";
import { chartPngs } from "./chart-png";
import { auditText } from "./convert";
import { el } from "./panel";

interface Hooks {
  sync: () => Promise<void>;
  /** 본문에 있는 도표 블록 */
  charts: () => backend.BlockView[];
  path: () => string;
  closed: () => void;
}

/** 올린 뒤 열리는지 다시 보는 간격과 그만두는 때 */
export const LIVE = { every: 10_000, until: 10 * 60_000 };

export function createPublish(root: HTMLElement, h: Hooks) {
  const text = (label: string, max: number, hint = "") => el("input", { type: "text", "aria-label": label, maxlength: String(max), placeholder: hint }) as HTMLInputElement;
  const button = (name: string, cls = "") => el("button", { type: "button", class: cls }, name) as HTMLButtonElement;
  const opens = (name: string, what: string) => {
    const b = button(name, "link");
    b.addEventListener("click", () => void backend.publishOpen(what).catch((e) => (msg.textContent = String(e))));
    return b;
  };

  // 처음: 올릴 곳
  const repo = text("저장소 주소", 200, "https://github.com/이름/이름.github.io");
  const name = text("페이지 이름", 60, "예: 나무 옆에서");
  const author = text("쓴 사람", 60, "비워도 됩니다");
  const support = text("후원 주소", 300, "비워도 됩니다. 예: https://github.com/sponsors/내아이디");
  const keep = button("이 저장소 쓰기", "primary");
  const cancel = button("그만두기");
  const place = el(
    "section",
    { class: "setup-step publish-place" },
    el("h2", {}, "올릴 곳"),
    el("p", {}, "글은 내 GitHub 저장소에 올라가고, GitHub Pages가 웹 페이지로 보여 줍니다. 돈이 들지 않고, 저장소는 내 것이라 여백이 없어져도 글은 남습니다."),
    el(
      "ol",
      {},
      el("li", {}, opens("GitHub에서 새 저장소 만들기", "new"), ": 이름은 ", el("b", {}, "내아이디.github.io"), ", 공개(Public)로. 무료 계정은 공개 저장소만 페이지가 됩니다."),
      el("li", {}, "그 저장소의 주소를 아래에 적습니다."),
    ),
    el("label", {}, "저장소 주소", repo),
    el("label", {}, "페이지 이름", name),
    el("label", {}, "쓴 사람", author),
    el("label", {}, "후원 주소", support),
    el("p", { class: "muted" }, "적으면 글 끝에 \"이 글 후원하기\" 링크가 달리고, 이미 올린 글에도 붙습니다. 돈은 그 서비스에서 바로 받습니다. 여백은 끼지 않아 누가 얼마를 냈는지 모릅니다. 송금 링크는 실명이 보일 수 있으니 먼저 다른 휴대폰으로 열어 보세요."),
    el("p", { class: "muted" }, "올린 글과 여기 적은 이름과 후원 주소, GitHub 아이디는 누구나 볼 수 있습니다. 이메일은 올리지 않습니다. 여백은 GitHub 로그인을 받지 않고, 이 컴퓨터의 git에 되어 있는 로그인을 씁니다."),
    el("div", { class: "convert-actions" }, keep, cancel),
  );

  // 그다음: 이 글
  const title = text("글 제목", 200);
  const about = text("소개", 200, "비워도 됩니다. 글 목록과 링크 미리보기에 나옵니다");
  const pick = (key: keyof backend.PublishPick, label: string) => {
    const input = el("input", { type: "checkbox" }) as HTMLInputElement;
    return { key, input, label: el("label", {}, input, ` ${label}`) };
  };
  const picks = [pick("process", "쓴 때"), pick("sources", "출처"), pick("tokens", "AI에 쓴 토큰")];
  const supportOn = el("input", { type: "checkbox" }) as HTMLInputElement;
  const supportLine = el("p", { class: "publish-support" });
  const supportEdit = button("", "link");
  const audit = el("p", { class: "convert-audit", "aria-live": "polite" });
  const lists = el("div", { class: "convert-lists" });
  const frame = el("iframe", { class: "convert-preview", sandbox: "", title: "올라갈 모습" }) as HTMLIFrameElement;
  /** 틀은 화면을 연 동안만 있다 */
  const holder = el("div", {});
  const go = button("발행", "primary");
  const live = el("div", { class: "publish-live" });
  const where = el("p", { class: "publish-where" });
  const change = button("저장소와 이름 바꾸기", "link");
  const posts = el("ul", { class: "plain publish-posts" });
  const past = el("details", {}, el("summary", {}, "올린 글"), posts);
  const doc = el(
    "section",
    {},
    where,
    el("label", {}, "글 제목", title),
    el("label", {}, "소개", about),
    el("fieldset", { class: "publish-picks" }, el("legend", {}, "작성 기록"), ...picks.map((p) => p.label)),
    el("p", { class: "muted small" }, "글 옆 여백에 붙습니다. 타이핑 간격, 지운 글, 사람과 AI가 쓴 몫은 올리지 않습니다."),
    supportLine,
    audit,
    lists,
    holder,
    el("div", { class: "convert-actions" }, go),
    live,
    past,
  );
  const msg = el("p", { class: "setup-msg", "aria-live": "polite" });
  const close = button("닫기");
  root.replaceChildren(
    el(
      "div",
      { class: "setup-page convert-page publish-page" },
      el("h1", { id: "publish-title" }, "발행"),
      place,
      doc,
      msg,
      el("div", { class: "setup-foot" }, close),
    ),
  );
  root.hidden = true;

  let view: backend.PublishView | null = null;
  let charts: Record<number, string> = {};
  let ready = false;
  let busy = false;
  /** 늦게 온 답을 가린다 */
  let turn = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let watch: ReturnType<typeof setTimeout> | undefined;
  /** 이 화면이 보이는 글. 불러오기 전에는 없다 */
  let loaded: string | null = null;

  const ask = (): backend.PublishAsk => ({
    title: title.value,
    about: about.value,
    charts,
    pick: Object.fromEntries(picks.map((p) => [p.key, p.input.checked])) as unknown as backend.PublishPick,
    support: supportOn.checked,
  });

  function lock() {
    go.disabled = busy || !ready;
    keep.disabled = cancel.disabled = change.disabled = supportEdit.disabled = close.disabled = busy;
    for (const i of [title, about, repo, name, author, support]) i.readOnly = busy || loaded === null;
    for (const i of [supportOn, ...picks.map((p) => p.input)]) i.disabled = busy || loaded === null;
    for (const b of posts.querySelectorAll("button")) b.disabled = busy;
    go.textContent = view?.here ? "고쳐 발행" : "발행";
  }

  function draw(v: backend.PublishView) {
    view = v;
    where.replaceChildren(
      el("b", {}, v.name),
      " ",
      opens(v.site?.replace(/^https:\/\//, "") ?? "", "site"),
      " ",
      change,
    );
    // 돈이 갈 곳이라 맞는 주소인지 여기서 열어 볼 수 있게 한다
    supportEdit.textContent = v.support ? "주소 바꾸기" : "후원 링크 달기";
    supportLine.replaceChildren(...(v.support ? [el("label", {}, supportOn, " 글 끝에 후원 링크"), opens(v.support.replace(/^https:\/\//, ""), "support")] : []), supportEdit);
    posts.replaceChildren(...v.posts.map(row));
    past.hidden = !v.posts.length;
    lock();
  }

  function row(p: backend.PublishedPost): HTMLElement {
    const down = button("내리기", "link");
    down.setAttribute("aria-label", `${p.title} 내리기`);
    const reset = () => {
      delete down.dataset.sure;
      down.textContent = "내리기";
    };
    down.addEventListener("blur", reset);
    down.addEventListener("click", async () => {
      if (!down.dataset.sure) {
        down.dataset.sure = "1";
        down.textContent = "정말 내리기(저장소의 지난 기록에는 남습니다)";
        return;
      }
      await work("내리는 중…", async (path) => {
        const v = await backend.publishRemove(p.id, path);
        return () => {
          stopWatch();
          live.replaceChildren();
          draw(v);
          past.querySelector("summary")!.focus();
          msg.textContent = `내렸습니다: ${p.title}. 웹에서 사라지기까지 몇 분 걸립니다.`;
        };
      });
    });
    return el("li", {}, opens(p.title, p.id), " ", el("span", { class: "muted" }, p.date), " ", down);
  }

  /** 오래 걸리는 일 하나. 그동안 다른 것은 누를 수 없고, 화면도 닫지 않는다 */
  async function work(saying: string, run: (path: string) => Promise<() => void>) {
    const path = loaded;
    if (path === null || busy) return;
    busy = true;
    lock();
    msg.textContent = saying;
    try {
      const then = await run(path);
      busy = false;
      msg.textContent = "";
      then();
    } catch (err) {
      busy = false;
      msg.textContent = String(err);
    }
    lock();
  }

  /** 올릴 곳을 묻거나(true) 이 글을 보인다 */
  function askPlace(on: boolean) {
    place.hidden = !on;
    doc.hidden = on;
    cancel.hidden = !view?.repo;
    keep.textContent = view?.repo ? "저장" : "이 저장소 쓰기";
    if (on && view) [repo.value, name.value, author.value, support.value] = [view.repo, view.name, view.author, view.support];
  }

  async function refresh() {
    const path = loaded;
    if (path === null) return;
    const mine = ++turn;
    ready = false;
    lock();
    try {
      const v = await backend.publishPreview(ask(), path);
      if (mine !== turn) return;
      audit.textContent = v.audit.changed ? `문장 변경 ${v.audit.changed}곳. 발행할 수 없습니다` : auditText(v.audit);
      const list = (head: string, items: string[]) => (items.length ? [el("h3", {}, head), el("ul", {}, ...items.map((i) => el("li", {}, i)))] : []);
      lists.replaceChildren(...list("달라진 곳", v.audit.examples), ...list("채워야 할 빈칸", v.blanks), ...list("올리기 전 확인", v.before));
      frame.srcdoc = v.page;
      ready = v.audit.changed === 0 && !!title.value.trim();
      lock();
    } catch (err) {
      if (mine !== turn) return;
      audit.textContent = "";
      lists.replaceChildren();
      frame.srcdoc = "";
      msg.textContent = `만들지 못했습니다: ${err}`;
    }
  }

  function later() {
    turn++;
    ready = false;
    lock();
    clearTimeout(timer);
    timer = setTimeout(() => void refresh(), 300);
  }
  for (const i of [title, about]) i.addEventListener("input", later);
  for (const i of [supportOn, ...picks.map((p) => p.input)]) i.addEventListener("change", later);

  function stopWatch() {
    clearTimeout(watch);
    watch = undefined;
  }

  /** 올린 판이 웹에서 열리는지 본다. 처음에는 Pages를 켜야 하고, 켠 뒤에도 몇 분 걸린다 */
  function look(path: string, first: boolean) {
    stopWatch();
    const start = Date.now();
    const line = el("p", { class: "publish-state", role: "status" }, "올렸습니다. 웹에서 열리는지 보는 중입니다. 몇 분 걸립니다.");
    const help = el(
      "ol",
      { class: "publish-help" },
      el("li", {}, opens("저장소의 Pages 설정", "pages"), "을 엽니다."),
      el("li", {}, "Build and deployment의 Source는 ", el("b", {}, "Deploy from a branch"), ", Branch는 ", el("b", {}, "main"), "과 ", el("b", {}, "/ (root)"), "를 고르고 ", el("b", {}, "Save"), "를 누릅니다."),
    );
    const turnOn = el("div", {}, el("p", {}, "이 저장소에 처음 올렸다면 페이지를 한 번 켜야 합니다. 이미 켜져 있으면 그대로 두세요."), help);
    turnOn.hidden = !first;
    live.replaceChildren(line, turnOn);
    const once = async () => {
      const ok = await backend.publishLive(path).catch(() => false);
      if (watch === undefined || loaded !== path) return;
      if (ok) {
        stopWatch();
        turnOn.hidden = true;
        line.replaceChildren("웹에서 열립니다. ", opens("글 열기", view?.here ?? "site"));
      } else if (Date.now() - start < LIVE.until) {
        watch = setTimeout(once, LIVE.every);
      } else {
        stopWatch();
        turnOn.hidden = false;
        line.textContent = "아직 열리지 않습니다. 글은 저장소에 올라가 있습니다. 저장소의 Pages 설정을 보세요.";
      }
    };
    watch = setTimeout(once, 0);
  }

  go.addEventListener("click", () => {
    if (!ready) return;
    stopWatch();
    live.replaceChildren();
    void work("올리는 중… 처음에는 글꼴까지 올려 조금 걸립니다.", async (path) => {
      const first = !view?.posts.length;
      const v = await backend.publishDoc(ask(), path);
      return () => {
        draw(v);
        look(path, first);
      };
    });
  });

  for (const [b, first] of [
    [change, repo],
    [supportEdit, support],
  ] as const)
    b.addEventListener("click", () => {
      askPlace(true);
      msg.textContent = "";
      first.focus();
    });
  cancel.addEventListener("click", () => {
    askPlace(false);
    msg.textContent = "";
    title.focus();
  });
  keep.addEventListener("click", () =>
    work("저장소를 확인하는 중…", async (path) => {
      const old = view;
      const v = await backend.publishSetup(repo.value, name.value, author.value, support.value, path);
      const again = v.posts.length > 0 && old?.site === v.site && (old?.name !== v.name || old?.author !== v.author || old?.support !== v.support);
      return () => {
        stopWatch();
        live.replaceChildren();
        draw(v);
        askPlace(false);
        void refresh();
        title.focus();
        // 화면 끝의 알림은 미리보기에 밀려 보이지 않는다
        if (again) supportLine.append(el("span", { class: "muted", role: "status" }, "이미 올린 글에도 반영했습니다. 웹에는 몇 분 뒤에 보입니다."));
      };
    }),
  );

  function hide() {
    if (root.hidden || busy) return;
    loaded = null;
    turn++;
    clearTimeout(timer);
    stopWatch();
    holder.replaceChildren();
    root.hidden = true;
    h.closed();
  }
  close.addEventListener("click", hide);
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.isComposing && e.keyCode !== 229 && !root.hidden) hide();
  });

  return {
    close: hide,
    busy: () => busy,
    async show() {
      const mine = ++turn;
      loaded = null;
      view = null;
      ready = false;
      msg.textContent = audit.textContent = "";
      lists.replaceChildren();
      live.replaceChildren();
      frame.srcdoc = "";
      holder.replaceChildren(frame);
      place.hidden = doc.hidden = true;
      lock();
      root.hidden = false;
      close.focus();
      try {
        await h.sync();
        const path = h.path();
        const v = await backend.publishView(path);
        const made = await chartPngs(h.charts());
        if (mine !== turn) return;
        [title.value, about.value] = [v.title, v.about];
        for (const p of picks) p.input.checked = v.pick[p.key];
        supportOn.checked = v.support_here;
        charts = made;
        loaded = path;
        draw(v);
        askPlace(!v.repo);
        (v.repo ? title : repo).focus();
        if (v.repo) await refresh();
      } catch (err) {
        if (mine === turn) msg.textContent = `발행 화면을 열지 못했습니다: ${err}`;
      }
    },
  };
}
