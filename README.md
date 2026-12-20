# 여백

글을 쓰는 동안 옆에서 맥락을 읽고 자료를 모아두었다가, 부를 때 답하고 부를 때만 쓰는 도구.
AI를 얼마나 쓸지는 쓰는 사람이 정하고, 여백은 그것을 재거나 판단하지 않는다.

- 기획서: [docs/기획서.md](docs/기획서.md)
- 구조: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)

## 빌드

Rust stable(1.94.1 이상)과 Node.js 20 이상이 필요하다. 리눅스는 WebKitGTK 개발 패키지도 필요하다
(`libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev`). macOS는 Xcode 명령줄 도구만 있으면 된다.

```bash
cargo test --workspace
(cd crates/app/ui && npm install && npm test)
```

## 데스크톱 앱

```bash
cd crates/app/ui && npm install
npx tauri dev          # 개발: 화면을 고치면 바로 바뀐다
npx tauri build        # 배포판(.app, .dmg 등)
```

처음 열면 첫 실행 화면이 뜬다: Anthropic API 키(OS 키체인에만 저장), 역할별 모델, 서재 폴더(기본 `~/여백`. 동기화 폴더·네트워크 드라이브는 거부),
Claude Code 지난 대화 가져오기(선택. 내 말과 모델 말을 나눠 서재 `세션/`에 사본을 두고 비밀처럼 보이는 글은 지운다), 첫 글. 나중에 막대의 "설정"에서 바꾼다.
다음부터는 서재에서 가장 최근에 고친 글이 바로 열린다.
패널의 "서재"에서 자료(PDF, DOCX, TXT·MD, CSV, HTML), 서재의 다른 글, 가져온 지난 대화를 한꺼번에 찾는다. 출처는 쪽, 글 제목, 날짜와 누가 한 말(당신/모델)로 보인다.
"자료 넣기"로 고른 파일은 서재 `자료/`에 복사된다(원본은 그대로). 대화와 써줘에는 쓰는 곳 문단으로 찾은 조각이 "서재 N"으로 함께 가고(눌러서 뺄 수 있다), 자료를 모을 때가 되면 서재에서 찾은 곳이 모델 없이 카드로 쌓인다.
자료를 모을 때 두뇌는 논문(Crossref, arXiv)을 먼저 찾는다. 논문 카드는 색인에 있고, 철회되지 않았고, 인용 구절이 초록이나 원문에 있을 때만 남는다. 카드 요약의 숫자는 인용 구절에 있어야 한다.

`새 글`로 서재에 글을 만들고, `열기`(⌘O)로 글 파일(`글/<제목>/본문.txt`)을 열고 ⌘S로 저장한다. 입력이 4초 멈출 때와 창을 닫거나 앱을 끌 때 고친 글을 묻지 않고 저장한다(닫을 때 저장하지 못하면 묻는다). 목적은 같은 폴더의 `목적.txt`(패널에서 고친다). 기록은 글 옆 `.yeobaek/본문.txt.db`에 남는다.

쓰다가 신호가 쌓이고 입력이 멈추면 웹에서 자료를 찾아 패널 "모은 것"에 카드로 쌓는다(저장하지 않아도 쌓인다).
링크가 열리고 인용 구절이 원문에 있는 카드만 남는다. 설정은 `~/.config/yeobaek/config.toml`:

```toml
[models]
chat = "anthropic/claude-opus-5-5"   # 패널 대화. 시험: "mock/echo"
auto = "anthropic/claude-opus-5-5"   # 자동 수집. 시험: "mock/http://127.0.0.1:8765" (그 주소의 /mock 쪽을 출처로 댄다)
make = "anthropic/claude-opus-5-5"   # 써줘. 시험: "mock/echo"

[budget]                              # 자동 수집에만 걸린다
auto_tokens_per_day = 200000
auto_searches_per_day = 50

[library]                             # 첫 실행에서 정한다
root = "/Users/me/여백"

[import]
claude_code = true                    # 켜 두면 앱을 열 때 새 대화를 더 가져온다
```

키는 설정 파일에 없다. 키체인에 없으면 `ANTHROPIC_API_KEY` 또는 `ant auth login`을 쓴다.

## 터미널

```bash
cargo run -p yeobaek-daemon -- ask -f 글/첫글/본문.txt 이 문단 근거가 충분해?
cargo run -p yeobaek-daemon -- ask -m mock/echo 네트워크 없이 시험
```

키는 앱에서 키체인에 넣은 것을 먼저 쓰고, 없으면 `ant auth login` 또는 `ANTHROPIC_API_KEY`.

## 크레이트

| 크레이트 | 하는 일 |
| --- | --- |
| `yeobaek-core` | 문단, 유사도, 키워드, 신호, 편집→신호, 트리거, "지금", 차단 함수, 목적. 순수 함수 |
| `yeobaek-brain` | 모델 프록시, Anthropic 연결(웹 검색), 출처 확인, 설정, 시험용 두뇌. 출력은 늘 차단 함수를 지난다 |
| `yeobaek-store` | 글별 기록(SQLite). 이벤트는 append-only |
| `yeobaek-library` | 서재 뿌리, 글자 뽑기(PDF·DOCX 등), 색인과 한국어 검색(FTS5) |
| `yeobaek-app` | 데스크톱 앱(Tauri 2). 화면은 `crates/app/ui`(TypeScript, CodeMirror 6) |
| `yeobaek-daemon` | 실행 파일 `yeobaek` |

## 지금 상태

개발 순서 9단계까지(1묶음 코드 끝. 실제 API 키로 글 한 편 쓰기 확인 남음). 10단계(2묶음)는 10-2 학술 검색과 검증까지. 데스크톱 앱에서 글을 열고 저장하며, 키 입력과 신호(새 키워드, 썼다 지운 표현, 오래 멈춤, 문단 완성)가 기록된다.
패널 "지금"(초점 낱말, 망설인 곳, 목적과의 거리, 오늘 쓴 양, 다음 수집까지)이 입력이 멈출 때만 갱신되고, 목적을 패널에서 고친다.
신호가 기준을 넘고 멈추면 자료를 모아 출처를 확인한 카드만 쌓는다(호출마다 기준이 기록된다).
패널 맨 아래 대화창에서 묻는다. 칸 아래 보이는 항목만 함께 가고 눌러서 뺄 수 있다. 앱을 다시 열면 지난 대화와 지난 세션(숫자와 원문으로만 압축)이 이어진다.
써줘(노션 AI처럼): 빈 줄에서 Space, ⌘/Ctrl+J, 또는 글을 선택하면 뜨는 "AI" 버튼으로 그 자리에 칸이 열린다.
"웹에서 찾기"를 켜 두면 웹을 찾아 쓰고 [1]로 출처를 단다. 링크가 열리고 인용 구절이 원문에 있는 출처만 남고(나머지 번호는 `[확인 필요]`),
남은 출처는 "모은 것"에도 쌓인다. 미리보기는 넣기를 눌러야 본문이 되고,
넣은 구간은 작성 출처(내부용, 보여주지 않음)에 AI로 남아 신호에서 빠진다. 칸이 열린 동안 맥락으로 가는 본문 문단이 옅게 표시된다.
