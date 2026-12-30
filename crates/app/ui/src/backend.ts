// 앱(Rust) 명령. 화면은 파일을 직접 읽거나 쓰지 않는다.
// 타입은 Rust 쪽(session.rs, core::now)과 모양이 같아야 한다.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

import { rememberAi } from "./ai";
import type { Edit } from "./input";

export type Gate = "weight" | "idle" | "cooldown" | "text";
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
  /** hold: 자동 수집이 쉬는 까닭. "busy"(찾는 중), "over_budget"(하루 한도), "stopped: 까닭" */
  next: { weight: number; threshold: number; waiting_on: Gate[]; hold: string | null };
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

/** 찾은 카드를 버린 까닭(brain의 DropKind) */
export type DropKind =
  | "known"
  | "echo"
  | "long"
  | "numbers"
  | "quote"
  | "closed"
  | "format"
  | "unseen"
  | "retracted"
  | "unchecked";

/** 수집이 끝났다는 알림(앱이 보낸다) */
export interface CollectedNote {
  added: number;
  /** 버린 카드의 까닭과 수, 많은 것부터(수집만) */
  dropped?: [DropKind, number][];
  error: string | null;
  /** 어느 글의 일이었나. 모아 둔 새 글(RSS)에서 온 것이면 null */
  path: string | null;
  /** 자동 수집이 지금 쉬는 까닭(Now.next.hold와 같다) */
  hold: string | null;
}

export interface Status {
  weight: number;
  signals: number;
  out_of_sync: boolean;
  /** 저장은 했지만 알릴 것(밖에서 고친 글을 옛 판으로 남김, 기록 실패) */
  notice?: string | null;
  /** 입력이 멈췄을 때만 온다 */
  now: Now | null;
  /** "지금"과 같이 멈췄을 때만 온다 */
  cards: Card[] | null;
  /** 검토 보기. 켰을 때, 멈췄을 때만 온다 */
  review: ReviewView | null;
  /** 곧 필요할 자료. 멈췄을 때만 온다 */
  predictions: PredictView | null;
}

// 곧 필요할 자료(predict.rs)

/** 두뇌가 예측한 다음 주제. 카드는 미리 찾아 접어 둔 것이다 */
export interface PredictionView {
  id: number;
  topic: string;
  why: string;
  terms: string[];
  at: number;
  cards: Card[];
}

export interface PredictView {
  /** 아직 열린 예측, 최근 것부터 */
  open: PredictionView[];
  hits: number;
  missed: number;
  /** 최근에 닫힌 예측, 최근 것부터. cards: 찾아 둔 카드 수 */
  recent: { topic: string; hit: boolean; at: number; cards: number }[];
}

// 검토 보기(review.rs)

export type PointKind = "counterexample" | "hidden_premise" | "alternative" | "overgeneralization" | "vague_definition";

/** 검토한 주장 하나. 반박은 차단 함수를 지났다 */
export interface ClaimView {
  hash: string;
  sentence: string;
  /** 편집기 위치 [from, to) */
  range: [number, number];
  /** 견딘 주장(결정적인 반박을 찾지 못함) */
  holds: boolean;
  points: { kind: PointKind; text: string }[];
  /** 이 주장이 맞으려면 */
  conditions: string[];
}

export interface ReviewView {
  on: boolean;
  /** 본문에 지금 있는, 검토를 마친 주장. 본문 차례대로 */
  claims: ClaimView[];
  /** 아직 검토하지 않은 후보 수 */
  waiting: number;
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

/** 지난번 작업의 압축 결과 */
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
  title: string;
  text: string;
  purpose: PurposeView;
  now: Now;
  cards: Card[];
  chat: ChatView;
  review: ReviewView;
  predictions: PredictView;
  blocks: BlockView[];
  lost?: LostView | null;
  /** 기록 파일이 깨져 새로 시작했다. `.yeobaek/`에 옮겨 둔 깨진 기록의 이름 */
  damaged?: string | null;
}

/** 저장하지 못하고 꺼진 글(lost.rs) */
export interface LostView {
  at_ms: number;
  /** 지금 글과 다른 가운데: 잃은 글의 것 */
  lost: string;
  /** 지금 글의 그 자리 */
  here: string;
  /** `.yeobaek/판/`에 남긴 파일 */
  file: string | null;
}

// 아티팩트 블록(block.rs)

export type BlockKind = "chart" | "table" | "quote" | "photo";
export const KIND_TEXT: Record<BlockKind, string> = { chart: "도표", table: "표", quote: "인용", photo: "사진" };

/** 그리기 명세. x, y는 칸 번호(0부터) */
export interface ChartSpec {
  type: "bar" | "line";
  x: number;
  y: number[];
  log: boolean;
}

/** 근거 확인을 지난 블록 한 버전 */
export interface BlockData {
  kind: BlockKind;
  title: string;
  columns: string[];
  rows: string[][];
  /** 행마다 sources 번호(1부터) */
  row_sources: number[];
  sources: { title: string; locator: string }[];
  chart: ChartSpec | null;
  quote: { text: string; source: number } | null;
  /** 사진: 그림 파일과 만든 모델. 바이트는 BlockView.image로 온다 */
  image?: { file: string; mime: string; model: string; prompt: string } | null;
}

export interface BlockView {
  id: number;
  kind: BlockKind;
  caption: string;
  /** 지금 버전(0이면 아직 없음) */
  version: number;
  data: BlockData | null;
  versions: { version: number; at: number; model: string; request: string }[];
  /** 방금 요청을 만들지 않았거나 실패한 까닭 */
  declined: string | null;
  /** 방금 요청에서 근거와 맞지 않아 버린 행 수 */
  dropped: number;
  /** 사진: 지금 버전의 그림(data: 주소) */
  image: string | null;
  /** 다른 모델로 비교한 버전(비교 요청의 답에만) */
  candidate: { version: number; model: string; data: BlockData | null; image: string | null } | null;
}

export const newBlock = (kind: BlockKind) => invoke<number>("new_block", { kind });
/** model이 있으면 그 모델로(없으면 역할의 모델), compare면 지금 버전을 두고 비교 후보로 */
/** 카드를 놓은 블록을 채운다(11-3). 인용은 구절 그대로, 표·도표는 그 카드의 구절만 근거로 */
export const cardBlock = (id: number, card: string) => invoke<BlockView>("card_block", { id, card });
export const makeBlock = (
  id: number,
  instruction: string,
  cursor: number | null,
  exclude: string[],
  model: string | null = null,
  compare = false,
) => invoke<BlockView>("make_block", { id, instruction, cursor, exclude, model, compare });
export const blockView = (id: number) => invoke<BlockView>("block_view", { id });
export const setBlockVersion = (id: number, version: number) => invoke<BlockView>("set_block_version", { id, version });
export const setBlockCaption = (id: number, caption: string) => invoke<BlockView>("set_block_caption", { id, caption });

/** `from`이 있으면 그 폴더(서재의 글/)에서 연다 */
export async function pickDoc(from?: string | null): Promise<string | null> {
  const picked = await open({
    multiple: false,
    directory: false,
    defaultPath: from ?? undefined,
    filters: [{ name: "글", extensions: ["txt", "md"] }],
  });
  return typeof picked === "string" ? picked : null;
}

/** 폴더 하나를 고른다(서재) */
export async function pickFolder(from?: string | null): Promise<string | null> {
  const picked = await open({ multiple: false, directory: true, defaultPath: from ?? undefined });
  return typeof picked === "string" ? picked : null;
}

// 첫 실행과 설정(setup.rs)

/** 키가 어디서 오나. 키 자체는 화면으로 돌아오지 않는다 */
export type KeySource = "keychain" | "environment" | "missing";

export interface Models {
  chat: string;
  auto: string;
  make: string;
  /** 사진 블록. 비어 있으면 고르지 않음 */
  photo: string;
}

/** 사용자가 더한 AI 연결(links.rs). 키는 없다 */
export interface Link {
  name: string;
  kind: "api" | "cli";
  url: string;
  keyed: boolean;
  model: string;
  command: string;
}
export type LinkView = Link & { id: string };
/** CLI 하나가 이 컴퓨터에서 어떤가. installed는 로그인했는지 물어볼 길이 없다 */
export interface CliView {
  id: string;
  name: string;
  state: "missing" | "logged_out" | "installed" | "ready";
  install: string;
  login: string;
}
export interface ModelChoices {
  choices: Choice[];
  images: Choice[];
  notes: string[];
  clis: CliView[];
}

/** 쓰는 화면의 글씨(설정 [editor]) */
export interface Editor {
  /** sans, serif, mono, 또는 글꼴 이름 */
  font: string;
  size: number;
  line_height: number;
  width: number;
}

/** 글만 읽기(11-2) */
export interface Said {
  text: string;
  /** 모델 글이 본문을 되풀이해서 사용자의 본문 문장을 대신 보여준다 */
  own: boolean;
}

export interface ReadingView {
  done: { at: number; brain: string; model: string } | null;
  rows: { field: string; purpose: string | null; read: Said | null }[];
  claims: { said: Said; quote: string; range: [number, number] | null }[];
  unquoted: number;
  fit: { has_topic: boolean; covered: string[]; missing: string[]; avoided: string[] };
  stale: boolean;
  chars: number;
  min_chars: number;
}

// 변환(convert.rs)

export type ConvertFormat = "html" | "markdown" | "pdf" | "docx" | "acm" | "ieee" | "kcc";
/** 변환할 때 고친 제목(비었으면 글의 제목)과 학회 형식의 저자 정보. 글 옆에 기억한다 */
export interface PaperInfo {
  title?: string;
  blind: boolean;
  title_en: string;
  authors: Author[];
  keywords: string;
}
export interface Author {
  name: string;
  name_en: string;
  org: string;
  org_en: string;
  email: string;
}
export interface ConvertView {
  /** 스크립트 없는 HTML 문서. sandbox 틀에만 넣는다 */
  preview: string;
  /** 붙여 넣을 조각(HTML일 때) */
  rich: string;
  plain: string;
  source: string;
  audit: { sentences: number; changed: number; examples: string[] };
  changes: string[];
  blanks: string[];
  before: string[];
  saved: string | null;
}
/** charts: 도표 블록 번호 → 화면이 그린 PNG(base64) */
export const convertDoc = (format: ConvertFormat, title: string, charts: Record<number, string>, paper: PaperInfo | null, save: boolean, path: string) =>
  invoke<ConvertView>("convert_doc", { ask: { format, title, charts, paper, save }, path });
export const convertStart = (path: string) => invoke<{ title: string; paper: PaperInfo }>("convert_start", { path });
export const savePaperInfo = (info: PaperInfo, path: string) => invoke<void>("save_paper_info", { info, path });

// 발행(publish/)

/** 글 옆에 붙일 작성 기록 */
export interface PublishPick {
  process: boolean;
  sources: boolean;
  tokens: boolean;
}
export interface PublishedPost {
  id: string;
  title: string;
  date: string;
  updated: string | null;
  url: string;
}
export interface PublishView {
  /** 아직 정하지 않았으면 비어 있다 */
  repo: string;
  name: string;
  author: string;
  pick: PublishPick;
  /** 후원 주소. 없으면 비어 있다 */
  support: string;
  support_here: boolean;
  site: string | null;
  posts: PublishedPost[];
  /** 이 글이 올라가 있으면 그 번호 */
  here: string | null;
  title: string;
  about: string;
}
export interface PublishAsk {
  title: string;
  about: string;
  charts: Record<number, string>;
  pick: PublishPick;
  support: boolean;
}
export interface PublishPreview {
  /** 스크립트 없는 HTML 문서. sandbox 틀에만 넣는다 */
  page: string;
  audit: ConvertView["audit"];
  blanks: string[];
  before: string[];
}
export const publishView = (path: string) => invoke<PublishView>("publish_view", { path });
export const publishSetup = (repo: string, name: string, author: string, support: string, path: string) =>
  invoke<PublishView>("publish_setup", { repo, name, author, support, path });
export const publishPreview = (ask: PublishAsk, path: string) => invoke<PublishPreview>("publish_preview", { ask, path });
export const publishDoc = (ask: PublishAsk, path: string) => invoke<PublishView>("publish_doc", { ask, path });
export const publishRemove = (id: string, path: string) => invoke<PublishView>("publish_remove", { id, path });
export const publishLive = (path: string) => invoke<boolean>("publish_live", { path });
export const publishOpen = (what: string) => invoke<void>("publish_open", { what });

// 쓸거리 추천(suggest.rs)

/** 추천의 근거. 모델의 글이 아니라 앱이 보낸 재료다 */
export interface SuggestBasis {
  kind: "purpose" | "missing" | "paragraph" | "here" | "card" | "library" | "pin";
  title: string;
  text: string;
  range: Range | null;
  /** 모은 자료면 그 카드 */
  card: string | null;
}
/** 추천 하나의 글. 다시 쓸 때마다 하나씩 는다 */
export interface SuggestVersion {
  what: string;
  why: string;
  /** 추천 글. 쓰지 못했으면 빈 글 */
  text: string;
  /** 써줘와 같은 요청 번호. 넣을 때 편집에 단다 */
  make: number | null;
  /** 넣을 자리: 이 문단 바로 뒤. 모르면 null */
  after: Range | null;
  /** 그 문단의 끝 */
  tail: string;
  basis: SuggestBasis[];
}
export interface SuggestItem {
  event: number;
  index: number;
  /** 이 추천의 글이 지금 본문에 있다(되돌리면 거짓) */
  placed: boolean;
  /** 치웠다 */
  off: boolean;
  /** 처음 쓴 것부터. 마지막이 지금 글이다 */
  versions: SuggestVersion[];
}
export interface SuggestView {
  /** 보여 주는 묶음. `event`로 같은 묶음을 다시 부른다 */
  done: { event: number; at: number; brain: string; model: string } | null;
  /** 그 묶음 뒤에 새 추천이 온 때 */
  newer: number | null;
  items: SuggestItem[];
  /** 앞의 묶음에서 넣지 않은 추천, 새것부터. 치운 것도 든다 */
  past: SuggestItem[];
  /** 추천할 수 없는 까닭 */
  short: string | null;
  /** 저절로 하는 추천이 지금 도는 중 */
  running: boolean;
  /** 저절로 받게 켜 두었는데 쉬는 까닭 */
  resting: string | null;
}

export interface ProviderKey {
  provider: string;
  name: string;
  source: KeySource;
  placeholder: string;
}

export interface Choice {
  id: string;
  label: string;
}

export interface SetupView {
  first_run: boolean;
  /** 켤 때 설정 파일에서 읽지 못한 것 */
  config_error?: string | null;
  keys: ProviderKey[];
  keychain_error: string | null;
  models: Models;
  links: LinkView[];
  choices: Choice[];
  images: Choice[];
  library: string | null;
  default_library: string | null;
  /** 센 수는 서재를 훑거나 가져오는 중이면 없다 */
  sessions: { found: number; projects: number; enabled: boolean; imported_turns?: number; only_copies?: number };
  editor: Editor;
}

export interface Imported {
  sessions: number;
  unchanged: number;
  turns: number;
  redacted: number;
  failed: string[];
}

export async function setupView(): Promise<SetupView> {
  const v = await invoke<SetupView>("setup_view");
  rememberAi(v.links);
  return v;
}
/** 키는 이 호출로 한 번 건너가 키체인에만 들어간다 */
export const saveKey = (provider: string, key: string) =>
  invoke<{ key: KeySource; note: string | null }>("save_key", { provider, key });
export const deleteKey = (provider: string) => invoke<SetupView>("delete_key", { provider });
/** 키가 있는 회사의 모델 목록과 Claude Code. 회사에 물으므로 늦게 온다 */
export const modelChoices = () => invoke<ModelChoices>("model_choices");
/** AI 연결을 더한다(setup.rs add_link). 키는 이 호출로 한 번 건너가 키체인에만 들어간다 */
export const addAi = (draft: Omit<Link, "keyed">, key: string) =>
  invoke<{ id: string; note: string | null }>("add_ai", { draft, key });
export const removeAi = (id: string) => invoke<SetupView>("remove_ai", { id });
/** 터미널을 열어 그 CLI를 설치하고(없으면) 로그인하게 한다. 무엇을 돌릴지는 앱이 안다 */
export const connectCli = (id: string) => invoke<void>("connect_cli", { id });
export const cliState = (id: string) => invoke<CliView["state"]>("cli_state", { id });
/** 짧은 질문을 하나 보내 정말 되는지 본다. 되면 할 말, 안 되면 까닭을 던진다 */
export const checkAi = (model: string) => invoke<string>("check_ai", { model });
export const saveModels = (models: Models) => invoke<SetupView>("save_models", { models });
export const editorSettings = () => invoke<Editor>("editor_settings");
/** 저장한 값(앱이 범위 안으로 맞춘 값)을 돌려준다 */
export const saveEditor = (editor: Editor) => invoke<Editor>("save_editor", { editor });
/** 자료원 하나(sources.rs): 설정, 오늘 부른 횟수, 마지막 결과 */
export interface SourceView {
  id: string;
  name: string;
  about: string;
  home: string;
  /** 직접 등록한 곳(지울 수 있다) */
  custom: boolean;
  /** 새 글을 계속 가져올 수 있는 곳인가 */
  watchable: boolean;
  /** 새 글을 가져오는 주기(시간). 0이면 안 한다 */
  every_hours: number;
  /** 들고 있는 새 글 수 */
  waiting: number;
  on: boolean;
  /** 하루에 찾는 횟수 */
  per_day: number;
  today: { searches: number; lookups: number; last: { at_ms: number; error: string | null } | null };
}
export const sourcesView = () => invoke<SourceView[]>("sources_view");
export const saveSource = (id: string, on: boolean, perDay: number, everyHours: number) =>
  invoke<SourceView[]>("save_source", { id, on, perDay, everyHours });
/** 직접 등록할 자료원(custom.rs). 키는 따로 건넨다 */
export interface CustomSource {
  name: string;
  kind: "feed" | "json";
  url: string;
  /** 키를 싣는 헤더 이름. 없으면 주소의 {key} 자리 */
  header: string | null;
  map: { list: string; title: string; link: string; text: string[] };
}
export interface Inspection {
  draft: CustomSource;
  lists: { path: string; count: number; fields: { path: string; sample: string }[] }[];
  samples: { title: string; url: string; text: string }[];
}
export const inspectSource = (draft: CustomSource, key: string, query: string) =>
  invoke<Inspection>("inspect_source", { draft, key, query });
export const addSource = (draft: CustomSource, key: string) => invoke<SourceView[]>("add_source", { draft, key });
export const removeSource = (id: string) => invoke<SourceView[]>("remove_source", { id });
/** 말로 바꾸기의 제안(manage.rs). 받기만 해서는 아무것도 바뀌지 않는다 */
export interface SourceChange {
  action: "on" | "off" | "per_day" | "every" | "remove" | "add";
  id: string;
  name: string;
  value: number;
  url: string;
}
export interface SourcePlan {
  changes: SourceChange[];
  /** 버린 제안의 까닭 */
  dropped: string[];
  /** 모델이 덧붙인 말 */
  note: string;
  model: string;
  usage: { input: number; output: number };
}
export const planSources = (ask: string) => invoke<SourcePlan>("plan_sources", { ask });
/** 한 번 물어 연결을 확인한다 */
export const checkSource = (id: string) => invoke<SourceView[]>("check_source", { id });
export const chooseLibrary = (path: string) => invoke<SetupView>("choose_library", { path });
export const importSessions = () => invoke<Imported>("import_sessions");
/** 가져오기를 끄고 가져온 것을 지운다. elsewhere: 이 서재에 사본이 없던 대화 */
export const forgetSessions = () =>
  invoke<{ sessions: number; turns: number; left: string[]; elsewhere: number; traces: boolean }>("forget_sessions");
export const newDoc = (title: string) => invoke<string>("new_doc", { title });

/** 이 글을 열 자리. 동기화 폴더의 글이면 앱이 서재에 사본을 만들지 묻고 사본의 경로를 준다. 그만두면 null */
export const placeDoc = (path: string) => invoke<string | null>("place_doc", { path });
export const openDoc = (path: string) => invoke<Opened>("open_doc", { path });
/** path: 화면이 본 글. 그사이 다른 글이 열렸으면 앱이 거절한다 */
export const recordEdits = (edits: Edit[], idle: boolean, path: string) =>
  invoke<Status>("record_edits", { edits, idle, path });
export const resync = (text: string, path: string) => invoke<Status>("resync", { text, path });
export const saveDoc = (text: string, path: string) => invoke<Status>("save_doc", { text, path });
/** 잃은 글로 바꾼다. 커서를 둘 자리를 돌려준다 */
export const restoreLost = (path: string) => invoke<number>("restore_lost", { path });
export const dropLost = (path: string) => invoke<void>("drop_lost", { path });
/** 카드의 `index`번째 출처를 브라우저로 연다 */
export const openSource = (card: string, index: number) => invoke<void>("open_source", { card, index });
/** 넣을 글 하나. 자리는 넣기 전 본문의 것 */
export interface Put {
  at: number;
  text: string;
}
/** listed: 출처 목록에 새로 더했나(아니면 이미 있던 번호) */
export interface Cited {
  n: number;
  listed: boolean;
  puts: Put[];
}
/** 카드의 `index`번째 출처를 커서가 있는 문장에 달려면 본문에 넣을 것. 본문은 화면이 바꾼다 */
export const cite = (card: string, index: number, cursor: number, path: string) => invoke<Cited>("cite", { card, index, cursor, path });
/** 낱말로 브라우저에 검색 결과를 연다. 사용자가 누를 때만 부른다 */
export const searchWeb = (words: string) => invoke<void>("search_web", { words });
export const savePurpose = (kind: PurposeKind, fields: [string, string][]) =>
  invoke<{ purpose: PurposeView; status: Status }>("save_purpose", { kind, fields });
export const initialPath = () => invoke<string | null>("initial_path");
export const listCards = () => invoke<Card[]>("list_cards");
/** 카드를 치우거나 되돌린다. 다시 그릴 모은 것과 미리 찾아 둔 자료을 준다 */
export const setCardOff = (card: string, off: boolean) => invoke<[Card[], PredictView]>("set_card_off", { card, off });
export const onCollected = (f: (note: CollectedNote) => void) =>
  listen<CollectedNote>("collected", (e) => f(e.payload));
/** 검토 보기를 켜고 끈다. 켜면 앱이 바로 한 번 검토한다 */
export const setReview = (on: boolean) => invoke<ReviewView>("set_review", { on });
export const reviewView = () => invoke<ReviewView>("review_view");
/** 맥락 없는 모델에게 본문만 읽힌다(사용자가 부를 때만) */
export const readDraft = () => invoke<ReadingView>("read_draft");
export const readingView = () => invoke<ReadingView>("reading_view");
/** 쓸거리와 추천 글을 받는다(사용자가 부를 때). `cursor`는 지금 쓰는 자리, 모르면 null */
export const suggestNow = (cursor: number | null) => invoke<void>("suggest_now", { cursor });
/** 추천 하나의 글을 다시 쓴다. `version`은 보고 있던 글, `ask`는 어떻게 고칠지(비었으면 다르게) */
export const rewriteSuggestion = (event: number, index: number, version: number, ask: string, cursor: number | null) =>
  invoke<void>("rewrite_suggestion", { event, index, version, ask, cursor });
/** `shown`은 보고 있는 묶음(SuggestView.done.event). null이면 마지막 묶음 */
export const suggestView = (shown: number | null) => invoke<SuggestView>("suggest_view", { shown });
/** 추천을 치우거나(`off`) 치운 것을 되돌린다 */
export const dismissSuggestion = (event: number, index: number, off: boolean) => invoke<void>("dismiss_suggestion", { event, index, off });
/** 멈추면 저절로 추천할지 */
export const setSuggesting = (on: boolean) => invoke<void>("set_suggesting", { on });
export const onSuggested = (f: (note: CollectedNote) => void) => listen<CollectedNote>("suggested", (e) => f(e.payload));
export const predictionsView = () => invoke<PredictView>("predictions_view");
/** 이 글에 쓴 토큰(spent.rs) */
export interface SpentView {
  /** 입력 + 출력. 다른 모델에게 시킨 것과 `before`까지 */
  total: number;
  /** 다시 읽은 것(캐시). `total`에 없다 */
  cached: number;
  /** 많이 든 것부터 */
  rows: { job: string; auto: boolean; calls: number; failed: number; tokens: number }[];
  /** 쓰임을 남기기 전 판이 적은 양 */
  before: number;
}
export const spentView = () => invoke<SpentView>("spent_view");
/** 두뇌를 부른 만큼 기록에 더했다는 알림. 어느 글인지 준다 */
export const onSpent = (f: (path: string) => void) => listen<string>("spent", (e) => f(e.payload));
/** 검토가 끝났다는 알림(added: 반박이나 견딤을 받은 주장 수) */
export const onReviewed = (f: (note: CollectedNote) => void) =>
  listen<CollectedNote>("reviewed", (e) => f(e.payload));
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

// 서재 검색(library::search)

export type HitKind = "material" | "writing" | "session";

/** 서재에서 찾은 조각 하나 */
export interface Hit {
  kind: HitKind;
  /** 자료: 파일 이름, 글: 제목, 대화: 프로젝트 이름 */
  title: string;
  /** 서재 안 경로 */
  locator: string;
  page: number | null;
  /** 대화: 말한 시각과 사람 */
  at_ms: number | null;
  speaker: "user" | "model" | null;
  text: string;
  snippet: string;
  score: number;
}

export interface Reindexed {
  read: number;
  unchanged: number;
  removed: number;
  failed: string[];
}

export interface MaterialsAdded {
  added: { path: string; existed: boolean }[];
  failed: string[];
  indexed: Reindexed;
}

/** 서재에 넣을 자료 파일들을 고른다(경로만. 복사와 읽기는 앱이 한다) */
export async function pickMaterials(): Promise<string[]> {
  const picked = await open({
    multiple: true,
    directory: false,
    filters: [{ name: "자료", extensions: ["pdf", "docx", "txt", "md", "markdown", "csv", "tsv", "html", "htm"] }],
  });
  if (picked === null) return [];
  return Array.isArray(picked) ? picked : [picked];
}

export const addMaterials = (paths: string[]) => invoke<MaterialsAdded>("add_materials", { paths });
export const searchLibrary = (query: string) => invoke<Hit[]>("search_library", { query });
export const onLibraryIndexed = (f: (r: Reindexed) => void) =>
  listen<Reindexed>("library-indexed", (e) => f(e.payload));

// 닫기(lib.rs begin_close): 앱이 닫기 전에 저장을 부탁한다. 받았다고 먼저 답해야 앱이 대신 저장하지 않는다
export const onCloseRequested = (f: () => void) => listen("close-requested", () => f());
export const closeAck = () => invoke<void>("close_ack");
/** 글을 저장하지 못했다. 닫거나(`closing`) 다른 글을 열려면 어떻게 할지 앱이 묻는다.
 * 창의 confirm()은 대화상자 플러그인이 비동기로 바꿔 놓아 그냥 부르면 늘 참이다. 묻지 못했으면 떠나지 않는다 */
export const askUnsaved = (closing: boolean) =>
  invoke<"retry" | "leave" | "stay">("ask_unsaved", { closing }).catch(() => "stay" as const);
export const closeNow = () => invoke<void>("close_now");
export const closeCancel = () => invoke<void>("close_cancel");

// 같이 쓰기(beside.rs)

/** AI가 옆 칸에 쓴 한 문단 */
export interface BesideTurn {
  /** 써줘와 같은 요청 번호. 넣을 때 편집에 단다 */
  make: number;
  text: string;
  /** 넣을 자리: 그때 내가 쓰던 문단 바로 뒤. 모르면 null */
  after: Range | null;
  tail: string;
  /** 지금 본문에 있다 */
  placed: boolean;
}
export interface BesideView {
  on: boolean;
  turns: BesideTurn[];
  /** 아직 쓰지 않는 까닭 */
  short: string | null;
  running: boolean;
  /** 켜 두었는데 쉬는 까닭 */
  resting: string | null;
}
export const besideView = () => invoke<BesideView>("beside_view");
/** 켜면 바로 쓰기 시작한다 */
export const setBeside = (on: boolean) => invoke<void>("set_beside", { on });
/** 새로 쓰기 */
export const clearBeside = () => invoke<void>("clear_beside");
/** 쓰는 중인 글이 지금까지의 것 통째로 온다 */
export const onBesideLive = (f: (note: { path: string; text: string }) => void) =>
  listen<{ path: string; text: string }>("beside_live", (e) => f(e.payload));
export const onBeside = (f: (note: CollectedNote) => void) => listen<CollectedNote>("beside", (e) => f(e.payload));

/** 글 목록의 한 줄. `at`은 마지막으로 고친 때 */
export interface DocRow {
  path: string;
  title: string;
  at: number;
}
/** 서재의 글, 최근에 고친 것부터 */
export const listDocs = () => invoke<DocRow[]>("list_docs");
