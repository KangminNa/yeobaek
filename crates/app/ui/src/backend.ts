// 앱(Rust) 명령. 화면은 파일을 직접 읽거나 쓰지 않는다.
// 타입은 Rust 쪽(session.rs, core::now)과 모양이 같아야 한다.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

import type { Edit } from "./input";

export type Gate = "weight" | "idle" | "cooldown";
export type PurposeKind = "paper" | "essay";

export interface Hesitation {
  at_ms: number;
  deleted: string;
  sentence: string;
}

export interface Now {
  focus: string[];
  hesitations: Hesitation[];
  purpose: { has_topic: boolean; covered: string[]; missing: string[]; avoided: string[] };
  today: { typed: number; doc_chars: number };
  next: { weight: number; threshold: number; waiting_on: Gate[] };
}

export type CardKind = "evidence" | "counter" | "definition" | "related";

export interface Source {
  title: string;
  /** 확인을 통과한 주소 */
  locator: string;
  /** 원문에서 찾은 구절 */
  quote: string | null;
}

export interface Card {
  id: string;
  kind: CardKind;
  about: string;
  summary: string;
  sources: Source[];
  keywords: string[];
  anchor_text: string;
  status: string;
  trigger_reason: string;
  created_at_ms: number;
}

/** 수집이 끝났다는 알림(앱이 보낸다) */
export interface CollectedNote {
  added: number;
  error: string | null;
}

export interface Status {
  weight: number;
  signals: number;
  out_of_sync: boolean;
  /** 입력이 멈췄을 때만 온다 */
  now: Now | null;
  /** "지금"과 같이 멈췄을 때만 온다 */
  cards: Card[] | null;
}

export interface PurposeView {
  kind: PurposeKind;
  fields: [string, string][];
  version: number;
  layouts: Record<PurposeKind, string[]>;
}

export type ItemKind = "evidence" | "counter" | "structure" | "gap" | "info" | "check";

export interface Item {
  kind: ItemKind;
  text: string;
}

/** 대화 한 번(talk.rs Turn) */
export interface Turn {
  id: number;
  at: number;
  question: string;
  /** 차단 함수를 지난 항목 */
  items: Item[];
  /** 막은 항목 수 */
  blocked: number;
  error: string | null;
  model: string | null;
  /** 답이 아직 없다 */
  pending: boolean;
}

/** 칸 아래 "맥락" 줄의 항목. fixed는 뺄 수 없다 */
export interface ContextItem {
  key: string;
  label: string;
  fixed: boolean;
  /** 본문에서 이 항목이 가져가는 곳(편집기 위치 [from, to)). 없으면 본문 밖 항목 */
  ranges?: [number, number][];
}

/** 지난 세션의 압축 결과 */
export interface Recap {
  started_at: number;
  ended_at: number;
  summary: string;
  open_questions: string[];
  focus: string[];
}

export interface ChatView {
  turns: Turn[];
  previous: Recap | null;
  context: ContextItem[];
}

export interface Opened {
  path: string;
  text: string;
  purpose: PurposeView;
  now: Now;
  cards: Card[];
  chat: ChatView;
}

export async function pickDoc(): Promise<string | null> {
  const picked = await open({
    multiple: false,
    directory: false,
    filters: [{ name: "글", extensions: ["txt", "md"] }],
  });
  return typeof picked === "string" ? picked : null;
}

export const openDoc = (path: string) => invoke<Opened>("open_doc", { path });
export const recordEdits = (edits: Edit[], idle: boolean) =>
  invoke<Status>("record_edits", { edits, idle });
export const resync = (text: string) => invoke<Status>("resync", { text });
export const saveDoc = (text: string) => invoke<Status>("save_doc", { text });
export const savePurpose = (kind: PurposeKind, fields: [string, string][]) =>
  invoke<{ purpose: PurposeView; status: Status }>("save_purpose", { kind, fields });
export const initialPath = () => invoke<string | null>("initial_path");
export const listCards = () => invoke<Card[]>("list_cards");
export const onCollected = (f: (note: CollectedNote) => void) =>
  listen<CollectedNote>("collected", (e) => f(e.payload));
/** AI 쓰기 칸의 미리보기(write.rs Preview) */
export interface Preview {
  /** 요청 번호. 넣기, 이어서 고치기에 쓴다 */
  id: number;
  text: string | null;
  error: string | null;
  model: string | null;
  /** 웹에서 찾아 쓸 때 확인을 통과한 출처. 본문 [n]과 끝 목록의 순서와 같다 */
  sources: Source[];
  /** 확인하지 못해 뺀 출처 수(그 번호는 [확인 필요]가 된다) */
  dropped: number;
}

export type Range = [number, number];

export const writeContext = (cursor: number | null, selection: Range | null) =>
  invoke<ContextItem[]>("write_context", { cursor, selection });
export const make = (
  instruction: string,
  cursor: number | null,
  selection: Range | null,
  previous: number | null,
  exclude: string[],
  research: boolean,
) => invoke<Preview>("make", { instruction, cursor, selection, previous, exclude, research });

/** `cursor`는 편집기 위치(UTF-16). 커서 근처 문단이 맥락에 들어간다 */
export const chatView = (cursor: number | null) => invoke<ChatView>("chat_view", { cursor });
export const ask = (question: string, cursor: number | null, exclude: string[]) =>
  invoke<Turn>("ask", { question, cursor, exclude });
