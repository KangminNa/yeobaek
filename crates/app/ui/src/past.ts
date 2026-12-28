// 지난 알림: 막대에 떴던 알림을 때와 함께 정보 칸 맨 아래에 접어 둔다. 무엇이 잘못됐는지 나중에 적어 둘 수 있게 한다.
// 저장하지 않는다. 알림에는 파일 경로가 들어 있을 수 있고, 창을 닫으면 사라져도 된다. 글은 늘 textContent로 넣는다.

import { copy } from "./clipboard";
import { type Desk } from "./desk";
import { el } from "./panel";

export interface Past {
  text: string;
  first: number;
  last: number;
  times: number;
}

export const KEEP = 30;

/** 하나 더한다(맨 끝이 새것). 저장을 다시 해 볼 때처럼 같은 알림이 이어지면 한 줄로 센다 */
export function added(list: Past[], text: string, at: number): Past[] {
  const top = list.at(-1);
  if (top?.text === text) return [...list.slice(0, -1), { ...top, last: at, times: top.times + 1 }];
  return [...list, { text, first: at, last: at, times: 1 }].slice(-KEEP);
}

const two = (n: number) => String(n).padStart(2, "0");
const time = (at: number) => {
  const t = new Date(at);
  return `${t.getMonth() + 1}/${t.getDate()} ${two(t.getHours())}:${two(t.getMinutes())}`;
};

/** "12/28 14:05" 또는 "12/28 14:05 ~ 12/28 14:09, 8번" */
export const when = (p: Past) => (p.times === 1 ? time(p.first) : `${time(p.first)} ~ ${time(p.last)}, ${p.times}번`);

export function createPast(root: HTMLDetailsElement, d: Pick<Desk, "paint">) {
  let list: Past[] = [];
  const rows = el("ul", { class: "plain" });
  const all = el("button", { type: "button", class: "link" }, "모두 복사");
  const said = el("span", { class: "muted small", role: "status" });
  root.append(rows, all, " ", said);
  all.addEventListener("click", () => {
    const done = copy(list.map((p) => `${when(p)}  ${p.text}`).join("\n"));
    said.textContent = done ? "복사했습니다" : "복사하지 못했습니다";
  });

  function draw() {
    root.hidden = list.length === 0;
    said.textContent = "";
    rows.replaceChildren(...list.map((p) => el("li", {}, el("span", { class: "muted small" }, when(p)), el("div", {}, p.text))).reverse());
  }

  return {
    add(text: string) {
      list = added(list, text, Date.now());
      d.paint("past", draw); // 쓰는 동안은 옆 칸을 바꾸지 않는다
    },
    draw,
  };
}
