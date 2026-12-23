// 자료원 직접 등록: 주소를 넣고 → 불러와 보고 → (JSON이면 읽을 칸을 고르고) → 등록한다.
// 불러와 본 뒤 주소나 키를 고치면 다시 불러와야 등록할 수 있다. 키는 등록하거나 화면을 닫으면 칸에서 지운다.

import * as backend from "./backend";
import { el } from "./panel";

type Fields = backend.Inspection["lists"][number]["fields"];

/** 인용으로 쓰일 글의 미리보기(custom.rs의 json_entries와 같은 규칙). 첫 항목의 값으로 만든다 */
export function preview(fields: Fields, title: string, text: string[]): string {
  const at = (p: string) => fields.find((f) => f.path === p)?.sample ?? "";
  const values = text.map(at).filter(Boolean);
  const prose = values.length === 1 && !Number.isFinite(Number(values[0]));
  return prose ? `${at(title)} / ${values[0]}` : [at(title), ...values].join(", ");
}

export function createSourceForm(added: (next: backend.SourceView[]) => void) {
  const input = (label: string, attrs: Record<string, string> = {}) =>
    el("input", { type: "text", spellcheck: "false", autocomplete: "off", "aria-label": label, ...attrs }) as HTMLInputElement;
  const url = input("주소", { placeholder: "https://…", name: "url" });
  const name = input("이름", { placeholder: "비우면 피드 제목이나 주소로 정합니다", name: "name", maxlength: "40" });
  const key = input("키", { type: "password", placeholder: "키가 필요한 곳만", name: "key" });
  const header = input("키를 싣는 헤더 이름", { placeholder: "예: X-Api-Key", name: "header" });
  const query = input("시험 검색어", { placeholder: "예: 인구", name: "query" });
  const load = el("button", { type: "submit" }, "불러와 보기") as HTMLButtonElement;
  const save = el("button", { type: "button", class: "primary" }, "등록") as HTMLButtonElement;
  const msg = el("p", { class: "setup-msg", "aria-live": "polite" });
  const result = el("div", { class: "source-found" });
  const line = (label: string, i: HTMLElement) => el("label", { class: "source-field" }, el("span", {}, label), i);
  const queryLine = line("시험 검색어", query);
  const form = el(
    "form",
    {},
    line("주소", url),
    line("이름", name),
    queryLine,
    el(
      "details",
      {},
      el("summary", {}, "키가 필요한 곳"),
      el(
        "p",
        { class: "muted" },
        "주소에서 키가 들어갈 자리에 {key}라고 적거나, 헤더로 보내는 곳이면 헤더 이름을 적으세요. 키는 이 컴퓨터의 키체인에만 저장하고, 이 자료원에만 보냅니다.",
      ),
      line("키", key),
      line("헤더 이름", header),
    ),
    el("div", { class: "source-row" }, el("span", {}), load),
  ) as HTMLFormElement;
  const root = el(
    "section",
    { class: "setup-step source", id: "source-new" },
    el("h2", {}, "직접 등록"),
    el(
      "p",
      {},
      "RSS나 JSON API 주소를 넣으세요. 블로그는 첫 쪽 주소만 넣어도 RSS를 찾아봅니다. 검색이 되는 API는 검색어 자리에 {q}라고 적습니다.",
    ),
    el(
      "p",
      { class: "muted" },
      "{q}가 없으면 받은 목록에서 낱말이 맞는 것만 고릅니다. 그곳의 이용 조건이 저장과 AI 입력을 허락하는지는 직접 확인해 주세요.",
    ),
    form,
    result,
    msg,
  );

  let found: backend.CustomSource | null = null;
  /** 불러오는 사이에 고친 것을 알아본다 */
  let turn = 0;

  function forget() {
    turn++;
    found = null;
    result.replaceChildren();
    queryLine.hidden = !url.value.includes("{q}");
  }
  for (const i of [url, key, header, query]) {
    i.addEventListener("input", () => {
      forget();
      msg.textContent = "";
    });
  }

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    forget();
    const mine = turn;
    load.disabled = true;
    msg.textContent = "불러오는 중…";
    try {
      const draft: backend.CustomSource = {
        name: name.value,
        kind: "feed",
        url: url.value,
        header: header.value.trim() || null,
        map: { list: "", title: "", link: "", text: [] },
      };
      const got = await backend.inspectSource(draft, key.value, query.value);
      if (mine !== turn) return;
      found = got.draft;
      if (!name.value.trim()) name.value = found.name;
      show(got);
      msg.textContent = "불러왔습니다. 아직 등록하지 않았습니다.";
    } catch (err) {
      if (mine === turn) msg.textContent = `불러오지 못했습니다: ${err}`;
    } finally {
      load.disabled = false;
    }
  });

  function show(got: backend.Inspection) {
    const kind = got.draft.kind === "json" ? "JSON API" : "RSS";
    const samples = el(
      "ul",
      { class: "source-samples" },
      ...got.samples.map((s) => el("li", {}, el("strong", {}, s.title), el("div", { class: "muted" }, s.text))),
    );
    result.replaceChildren(
      el("p", {}, `${kind}입니다. ${got.draft.url}`),
      got.draft.kind === "json" ? picker(got) : got.samples.length ? samples : el("p", {}, "지금은 항목이 없습니다."),
      el("div", { class: "source-row" }, el("span", {}), save),
    );
  }

  function picker(got: backend.Inspection): HTMLElement {
    const map = got.draft.map;
    const select = (label: string) => el("select", { "aria-label": label }) as HTMLSelectElement;
    const list = select("항목 목록");
    const title = select("제목");
    const link = select("주소 칸");
    const texts = el("div", { class: "source-texts", role: "group", "aria-label": "인용할 글이나 값" });
    const sample = el("p", { class: "source-preview" });
    const option = (value: string, text: string) => {
      const o = el("option", { value }, text) as HTMLOptionElement;
      return o;
    };
    const label = (f: Fields[number]) => `${f.path}: ${f.sample}`;
    list.append(...got.lists.map((l) => option(l.path, `${l.path || "(맨 위)"} · ${l.count}개`)));
    list.value = map.list;
    const fields = () => got.lists.find((l) => l.path === list.value)?.fields ?? [];
    const tell = () => (sample.textContent = `인용될 글: ${preview(fields(), map.title, map.text)}`);

    function fill() {
      const fs = fields();
      title.replaceChildren(...fs.map((f) => option(f.path, label(f))));
      title.value = map.title;
      link.replaceChildren(option("", "없음(자료원 첫 쪽으로)"), ...fs.filter((f) => /^(https?:|\/)/.test(f.sample)).map((f) => option(f.path, label(f))));
      link.value = map.link;
      texts.replaceChildren(
        ...fs.map((f) => {
          const c = el("input", { type: "checkbox", value: f.path }) as HTMLInputElement;
          c.checked = map.text.includes(f.path);
          c.addEventListener("change", () => {
            // 고른 순서가 아니라 원래 칸 순서로
            const on = new Set([...texts.querySelectorAll<HTMLInputElement>("input:checked")].map((x) => x.value));
            map.text = fs.map((x) => x.path).filter((p) => on.has(p));
            tell();
          });
          return el("label", {}, c, " ", label(f));
        }),
      );
      tell();
    }
    list.addEventListener("change", () => {
      Object.assign(map, { list: list.value, title: fields()[0]?.path ?? "", link: "", text: [] });
      fill();
    });
    title.addEventListener("change", () => {
      map.title = title.value;
      tell();
    });
    link.addEventListener("change", () => (map.link = link.value));
    fill();
    return el(
      "div",
      {},
      line("항목 목록", list),
      line("제목", title),
      line("주소", link),
      el("p", {}, "인용할 글이나 값을 고르세요. 숫자나 여러 칸이면 한 줄 전체를 옮긴 인용만 통과합니다."),
      texts,
      sample,
    );
  }

  save.addEventListener("click", async () => {
    if (!found) return;
    save.disabled = true;
    try {
      const next = await backend.addSource({ ...found, name: name.value.trim() || found.name }, key.value);
      reset();
      added(next);
      msg.textContent = "등록했습니다. 위 목록에서 켜고 끌 수 있습니다.";
      url.focus();
    } catch (err) {
      msg.textContent = `등록하지 못했습니다: ${err}`;
    } finally {
      save.disabled = false;
    }
  });

  function reset() {
    form.reset();
    msg.textContent = "";
    forget();
  }
  forget();

  /** 말로 바꾸기에서 온 주소를 넣는다. 검색어나 키가 필요 없으면 바로 불러와 본다(등록은 사용자가 누른다) */
  function fill(address: string, called: string) {
    reset();
    url.value = address;
    name.value = called;
    forget();
    root.scrollIntoView({ block: "center" });
    if (/\{(q|key)\}/.test(address)) {
      msg.textContent = "나머지 칸을 채우고 불러와 보세요.";
      (address.includes("{q}") ? query : key).focus();
    } else {
      form.requestSubmit();
    }
  }

  return { root, reset, fill, said: (s: string) => void (msg.textContent = s) };
}
