// 추천 글이 본문의 어디에 어떤 꼴로 들어가나. 화면을 모르는 순수 함수만 둔다(place.test.ts).
// 지우는 글은 없다. 앱은 넣은 글이 추천 글과 앞뒤 공백만 다를 때만 AI가 쓴 글로 인정한다(session.rs).

import type { Text } from "@codemirror/state";

import type { Range } from "./backend";
import { MARKER } from "./block-mark";

/** 빈 줄 없이 이어진 글이 이보다 길면 줄 하나가 문단이다(place.rs의 pieces와 같다) */
const LONG = 600;

/** 글쓴이가 채우거나 확인할 곳: `[누가 앉아 있었는지]`, `[확인 필요]`. 출처 번호 `[1]`은 아니다 */
export const TODO = /\[(?!\d+\])[^[\]\n]{2,80}\]/;
const UNCHECKED = "[확인 필요]";
/** 앱이 글 끝에 단 출처 목록 */
const SOURCES = /\n\n\[1\] (?:(?!\n\n)[^])*$/;
/** 본문에 있는 그 목록의 첫 줄. 주소로 끝난다(손으로 단 목록은 아니다) */
const SOURCE_LINE = /^\[1\] .*, https?:\/\/\S+$/;

/** 추천 글을 쓴 글과 출처 목록으로 가른다 */
export function splitSources(text: string): [string, string] {
  const own = text.replace(SOURCES, "");
  return [own, text.slice(own.length).trim()];
}

export interface Place {
  from: number;
  insert: string;
  /** 넣은 뒤에 고를 곳: 첫 빈칸. 없으면 글 끝(출처 목록 앞)의 커서 */
  select: Range;
}

/** `after` 문단 바로 뒤에 한 문단으로 넣는다. 모르면 커서가 있는 문단 뒤에, 커서가 빈 줄이면 그 줄에 */
export function placeText(doc: Text, after: Range | null, cursor: number, text: string): Place {
  const words = (n: number) => n >= 1 && n <= doc.lines && doc.line(n).text.trim() !== "";
  const block = (n: number) => n <= doc.lines && MARKER.test(doc.line(n).text);
  const lineOf = (pos: number) => doc.lineAt(Math.min(pos, doc.length));
  /** 이 줄 아래 첫 글이 앱이 단 출처 목록이면 그 끝 줄. 아니면 0 */
  const listBelow = (n: number) => {
    let end = n + 1;
    while (end <= doc.lines && !words(end)) end++;
    if (end > doc.lines || !SOURCE_LINE.test(doc.line(end).text)) return 0;
    while (end < doc.lines && /^\[\d+\] /.test(doc.line(end + 1).text)) end++;
    return end;
  };

  const [own, sources] = splitSources(text);
  const at = lineOf(after ? after[1] : cursor);
  let last = at.number;
  let from = at.from;
  /** 빈 줄 없이 줄만 바꿔 문단을 나누는 글 */
  let tight = false;
  if (words(at.number)) {
    let first = after ? lineOf(after[0]).number : at.number;
    if (!after) {
      while (words(first - 1)) first--;
      while (words(last + 1)) last++;
      if (last > first && doc.line(last).to - doc.line(first).from > LONG) first = last = at.number;
    }
    // 문단에 붙은 블록은 그 문단의 것이다
    while (block(last + 1)) last++;
    tight = words(first - 1) || words(last + 1);
    from = doc.line(last).to;
  }
  // 출처가 달린 글이 앞 글과 그 출처 목록 사이에 끼면, 읽는 사람은 앞 글의 [1]을 이 글의 출처로 읽는다
  const list = sources ? listBelow(last) : 0;
  if (list) from = doc.line(list).to;
  // 여러 문단이거나 출처 목록이 붙은 글은 빈 줄로 가른다
  const gap = tight && !text.includes("\n") ? 1 : 2;
  const head = doc.sliceString(0, from);
  const tail = doc.sliceString(from);
  const pad = (have: number) => "\n".repeat(Math.max(0, gap - have));
  const before = head.trim() ? pad(/\n*$/.exec(head)![0].length) : "";
  const behind = tail.trim() ? pad(/^\n*/.exec(tail)![0].length) : "";

  const start = from + before.length;
  const blank = [...own.matchAll(new RegExp(TODO, "g"))].find((m) => m[0] !== UNCHECKED);
  return {
    from,
    insert: before + text + behind,
    select: blank ? [start + blank.index, start + blank.index + blank[0].length] : [start + own.length, start + own.length],
  };
}
