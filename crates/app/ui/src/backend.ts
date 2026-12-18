// 앱(Rust) 명령. 화면은 파일을 직접 읽거나 쓰지 않는다.

import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

import type { Edit } from "./input";

export interface Status {
  weight: number;
  signals: number;
  out_of_sync: boolean;
}

export interface Opened {
  path: string;
  text: string;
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
export const recordEdits = (edits: Edit[], idleAt: number | null) =>
  invoke<Status>("record_edits", { edits, idleAt });
export const resync = (text: string) => invoke<Status>("resync", { text });
export const saveDoc = (text: string) => invoke<Status>("save_doc", { text });
