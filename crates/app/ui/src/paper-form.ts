// 학회 형식의 저자 칸(11-6): 심사용, 영문 제목, 저자들, 키워드. 고치면 알린다. 앱이 글 옆에 기억한다.

import type { Author, PaperInfo } from "./backend";
import { el } from "./panel";

const FIELDS: [keyof Author, string][] = [
  ["name", "이름"],
  ["org", "소속"],
  ["email", "이메일"],
  ["name_en", "영문 이름"],
  ["org_en", "영문 소속"],
];
const EMPTY: Author = { name: "", name_en: "", org: "", org_en: "", email: "" };

export function createPaperForm(changed: () => void) {
  const input = (label: string, value = "") => {
    const i = el("input", { type: "text", "aria-label": label, placeholder: label, maxlength: "300" }) as HTMLInputElement;
    i.value = value;
    i.addEventListener("input", changed);
    return i;
  };
  const blind = el("input", { type: "checkbox" }) as HTMLInputElement;
  blind.addEventListener("change", changed);
  const titleEn = input("영문 제목");
  const keywords = input("키워드(쉼표로)");
  const list = el("div", {});
  let rows: { root: HTMLElement; get: () => Author }[] = [];

  function add(a: Author) {
    const inputs = FIELDS.map(([key, label]) => [key, input(label, a[key])] as const);
    const drop = el("button", { type: "button", "aria-label": "이 저자 빼기" }, "빼기");
    const root = el("div", { class: "paper-author", role: "group", "aria-label": "저자" }, ...inputs.map(([, i]) => i), drop);
    const row = { root, get: () => Object.fromEntries(inputs.map(([k, i]) => [k, i.value])) as unknown as Author };
    drop.addEventListener("click", () => {
      rows = rows.filter((r) => r !== row);
      root.remove();
      more.focus();
      changed();
    });
    rows.push(row);
    list.append(root);
    return inputs[0][1];
  }
  const more = el("button", { type: "button" }, "저자 더하기");
  more.addEventListener("click", () => add(EMPTY).focus());

  const root = el(
    "div",
    { class: "paper-form", hidden: "" },
    el("h3", {}, "논문 정보"),
    el("p", { class: "muted" }, "이 글 옆에 기억하고 이 컴퓨터 밖으로 보내지 않습니다. IEEE와 ACM은 영문 칸을 먼저 씁니다. 요약은 본문 맨 앞의 \"# 요약\"에서 가져옵니다."),
    list,
    more,
    el("label", {}, "영문 제목", titleEn),
    el("label", {}, "키워드(IEEE, ACM)", keywords),
    el("label", {}, blind, " 심사용(저자 정보를 지웁니다)"),
  );

  return {
    root,
    value: (): PaperInfo => ({ blind: blind.checked, title_en: titleEn.value, keywords: keywords.value, authors: rows.map((r) => r.get()) }),
    set(p: PaperInfo) {
      blind.checked = p.blind;
      titleEn.value = p.title_en;
      keywords.value = p.keywords;
      rows = [];
      list.replaceChildren();
      for (const a of p.authors.length ? p.authors : [EMPTY]) add(a);
    },
  };
}
