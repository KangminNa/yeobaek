// 편집기 트랜잭션을 여백의 편집(Edit)으로 바꾼다. 화면을 모르는 순수 함수만 둔다.
// 모양은 Rust의 yeobaek_core::edit::Edit와 같다(필드 이름도 같아야 한다).

import { Annotation, type Transaction } from "@codemirror/state";

export type Via = "type" | "delete" | "paste" | "drop" | "undo" | "redo" | "other" | "replace" | "ai_write" | "ai_edit" | "block" | "cite";

/** 써줘 미리보기를 넣는 트랜잭션에 요청 번호를 단다. 앱이 미리보기와 같은 글인지 확인한다 */
export const aiMake = Annotation.define<number>();

export interface Edit {
  at_ms: number;
  /** 편집 시작 위치. UTF-16 코드 단위(자바스크립트 문자열 위치 그대로) */
  pos: number;
  deleted: string;
  inserted: string;
  via: Via;
  /** 써줘 요청 번호. ai_write, ai_edit에만 */
  make?: number;
}

/** CodeMirror의 userEvent로 출처를 정한다. 사용자 입력이 아니면(글 불러오기 등) null */
export function viaOf(tr: Transaction): Via | null {
  if (tr.isUserEvent("input.block")) return "block";
  if (tr.isUserEvent("input.cite")) return "cite";
  if (tr.isUserEvent("input.ai.edit")) return "ai_edit";
  if (tr.isUserEvent("input.ai")) return "ai_write";
  if (tr.isUserEvent("input.replace")) return "replace";
  if (tr.isUserEvent("input.paste")) return "paste";
  if (tr.isUserEvent("input.drop")) return "drop";
  if (tr.isUserEvent("undo")) return "undo";
  if (tr.isUserEvent("redo")) return "redo";
  if (tr.isUserEvent("delete")) return "delete";
  if (tr.isUserEvent("input")) return "type";
  if (tr.isUserEvent("move")) return "other";
  return null;
}

/**
 * 트랜잭션 하나의 변경들을 편집으로. 뒤쪽 변경부터 내보낸다.
 * 받는 쪽이 차례로 적용해도 앞쪽 위치가 밀리지 않게 하려는 것이다(여러 커서 편집).
 */
export function editsOf(tr: Transaction, via: Via, at: number): Edit[] {
  const out: Edit[] = [];
  const before = tr.startState.doc;
  const make = tr.annotation(aiMake);
  tr.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
    const e: Edit = {
      at_ms: at,
      pos: fromA,
      deleted: before.sliceString(fromA, toA),
      inserted: inserted.toString(),
      via: via === "type" && toA > fromA && inserted.length === 0 ? "delete" : via,
    };
    if (make !== undefined && (via === "ai_write" || via === "ai_edit")) e.make = make;
    out.push(e);
  });
  return out.reverse();
}

/**
 * 조합 전과 후의 본문을 비교해 편집 하나로 줄인다.
 * 한글 조합 중에 생긴 중간 글자(ㅎ, 하, 한)와 자모 지우기는 여기서 사라지고, 조합이 끝난 결과만 남는다.
 */
export function diff(before: string, after: string, at: number, via: Via = "type"): Edit | null {
  if (before === after) return null;
  let start = 0;
  const max = Math.min(before.length, after.length);
  while (start < max && before.charCodeAt(start) === after.charCodeAt(start)) start++;
  let endB = before.length;
  let endA = after.length;
  while (endB > start && endA > start && before.charCodeAt(endB - 1) === after.charCodeAt(endA - 1)) {
    endB--;
    endA--;
  }
  // 서로게이트 쌍(이모지 등)을 가르지 않게 경계를 맞춘다
  while (start > 0 && isLowSurrogate(before.charCodeAt(start))) start--;
  while (endB < before.length && isLowSurrogate(before.charCodeAt(endB))) {
    endB++;
    endA++;
  }
  const deleted = before.slice(start, endB);
  const inserted = after.slice(start, endA);
  return {
    at_ms: at,
    pos: start,
    deleted,
    inserted,
    via: inserted === "" && via === "type" ? "delete" : via,
  };
}

function isLowSurrogate(c: number): boolean {
  return c >= 0xdc00 && c <= 0xdfff;
}

/** 편집 목록을 본문에 차례로 적용한다. 시험과 확인용 */
export function applyEdits(doc: string, edits: Edit[]): string {
  for (const e of edits) {
    if (doc.slice(e.pos, e.pos + e.deleted.length) !== e.deleted) {
      throw new Error(`어긋남: ${e.pos}`);
    }
    doc = doc.slice(0, e.pos) + e.inserted + doc.slice(e.pos + e.deleted.length);
  }
  return doc;
}
