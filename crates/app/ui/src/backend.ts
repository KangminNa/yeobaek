// 앱(Rust) 명령. 화면은 파일을 직접 읽거나 쓰지 않는다.
// 타입은 Rust 쪽(session.rs, core::now)과 모양이 같아야 한다.

import { invoke } from "@tauri-apps/api/core";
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

export interface Status {
  weight: number;
  signals: number;
  out_of_sync: boolean;
  /** 입력이 멈췄을 때만 온다 */
  now: Now | null;
}

export interface PurposeView {
  kind: PurposeKind;
  fields: [string, string][];
  version: number;
  layouts: Record<PurposeKind, string[]>;
}

export interface Opened {
  path: string;
  text: string;
  purpose: PurposeView;
  now: Now;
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
