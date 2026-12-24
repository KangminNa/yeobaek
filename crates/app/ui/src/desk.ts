// 옆 칸의 기능들(추천 글, 대화, 블록, 읽기, 검토)이 화면(main.ts)에서 빌려 쓰는 것.
// 기능의 상태는 그 기능의 파일 안에만 둔다. 서로의 상태를 바꾸지 않는다.

import type { EditorView } from "@codemirror/view";

import type { Side } from "./columns";

export interface Desk {
  /** 편집기 */
  readonly view: EditorView;
  /** 열린 글이 있나 */
  opened(): boolean;
  /** 글을 열 때마다 는다. 기다리는 사이 다른 글을 열었으면 온 답을 그리지 않는다 */
  seq(): number;
  /** 편집기에 보이는 글 */
  path(): string;
  /** 입력이 멈춰 있나. 쓰는 중에는 옆 칸을 바꾸지 않는다 */
  idle(): boolean;
  /** 본문을 마지막으로 고친 때 */
  typedAt(): number;
  /** 글을 연 뒤 커서를 옮기거나 썼나. 아니면 커서는 그저 맨 앞에 있을 뿐이다 */
  moved(): boolean;
  /** 쓴 것을 앱에 보낸다 */
  flush(): Promise<void>;
  /** 쓴 것을 보내고, 앱이 지금 본문을 그대로 아는지 답한다(조합 중이거나 보내지 못했으면 거짓) */
  synced(): Promise<boolean>;
  /** 옆 칸을 바꾼다. 본문을 쓰는 중이면 맡아 두었다가 멈추면 그린다(같은 `key`는 마지막 것만). `hold`가 참인 동안에도 기다린다 */
  paint(key: string, draw: () => void, hold?: () => boolean): void;
  /** 닫혀 있는 옆 칸을 연다 */
  show(side: Side): void;
  notice(text: string): void;
}

export const $ = (id: string) => document.getElementById(id)!;

/** 화면에 적는 글쇠 이름 */
export const MOD = /Mac/.test(navigator.platform) ? "⌘" : "Ctrl+";

/** 커서 자리(열린 글이 없으면 null) */
export const cursor = (d: Desk) => (d.opened() ? d.view.state.selection.main.head : null);

/** 늦게 온 답이 다른 곳에서 쓰고 있는 초점을 뺏지 않게: 초점이 아무 데도 없을 때만 옮긴다 */
export const canFocus = () => !document.activeElement || document.activeElement === document.body;

/** 본문의 그 자리를 고르고 보인다. 그사이 글이 짧아졌으면 끝까지만 */
export function jump(d: Desk, [from, to]: [number, number]) {
  const end = d.view.state.doc.length;
  d.view.dispatch({ selection: { anchor: Math.min(from, end), head: Math.min(to, end) }, scrollIntoView: true });
  d.view.focus();
}
