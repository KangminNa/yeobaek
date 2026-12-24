// 패널의 기능들(대화, 블록, 읽기, 추천, 검토)이 화면(main.ts)에서 빌려 쓰는 것.
// 기능의 상태는 그 기능의 파일 안에만 둔다. 서로의 상태를 바꾸지 않는다.

import type { EditorView } from "@codemirror/view";

export interface Desk {
  /** 편집기 */
  readonly view: EditorView;
  /** 열린 글이 있나 */
  opened(): boolean;
  /** 글을 열 때마다 는다. 기다리는 사이 다른 글을 열었으면 온 답을 그리지 않는다 */
  seq(): number;
  /** 편집기에 보이는 글 */
  path(): string;
  /** 입력이 멈춰 있나. 쓰는 중에는 패널을 바꾸지 않는다 */
  idle(): boolean;
  /** 쓴 것을 앱에 보낸다 */
  flush(): Promise<void>;
  notice(text: string): void;
}

export const $ = (id: string) => document.getElementById(id)!;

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
