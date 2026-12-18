# 여백

글을 쓰는 동안 옆에서 맥락을 읽고 자료를 모아두었다가, 부를 때 답하고 부를 때만 쓰는 도구.
AI를 얼마나 쓸지는 쓰는 사람이 정하고, 여백은 그것을 재거나 판단하지 않는다.

- 기획서: [docs/기획서.md](docs/기획서.md)
- 구조: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)

## 빌드

Rust stable(1.85 이상)이 필요하다.

```bash
cargo test --workspace
cargo run -p yeobaek-daemon -- --help
```

## 크레이트

| 크레이트 | 하는 일 |
| --- | --- |
| `yeobaek-core` | 문단, 유사도, 신호, 트리거, 차단 함수, 목적. 순수 함수 |
| `yeobaek-brain` | `Brain` trait, 시험용 두뇌. 출력은 늘 차단 함수를 지난다 |
| `yeobaek-store` | 글별 기록(SQLite). 이벤트는 append-only |
| `yeobaek-library` | 서재 뿌리와 색인(FTS5) |
| `yeobaek-daemon` | 실행 파일 `yeobaek` |

## 지금 상태

개발 순서 1~2단계의 뼈대. `yeobaek library init`만 동작하고, 나머지 명령은 몇 단계에서 만드는지 알려주고 끝난다.
