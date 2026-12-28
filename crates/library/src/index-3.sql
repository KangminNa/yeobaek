-- 얼려 둔 서재 색인의 모양(판 3). **이 파일은 고치지 않는다.** 사용자의 컴퓨터에 이미 있는 파일이 이 모양이다.
-- 시험이 이것으로 만든 파일을 지금 앱으로 열어, 새로 만든 파일과 모양이 같아지는지 본다. 다르면: 다시 만들 수 있는 files·chunks는 `INDEX_VERSION`을 올리고, turns·imports는 `prepare`에 옮기는 코드를 넣는다.
-- 옮기는 코드를 넣은 판을 내보낸 뒤 또 바꾸게 되면, 그때의 모양을 다음 번호의 파일로 하나 더 얼린다.

-- 색인한 파일(서재 뿌리에서 본 경로, `/`로 잇는다). 크기와 고친 시각이 같으면 다시 읽지 않는다
CREATE TABLE IF NOT EXISTS files (
    path       TEXT    PRIMARY KEY,
    hash       TEXT    NOT NULL,
    kind       TEXT    NOT NULL,
    origin     TEXT    NOT NULL CHECK (origin IN ('material', 'writing')),
    size       INTEGER NOT NULL,
    mtime      INTEGER NOT NULL,
    indexed_at INTEGER NOT NULL,
    error      TEXT
);
-- 파일을 문단 묶음으로 나눈 조각. 검색 결과의 단위(쪽 번호와 함께)
CREATE TABLE IF NOT EXISTS chunks (
    id   INTEGER PRIMARY KEY,
    path TEXT    NOT NULL,
    page INTEGER,
    text TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS chunks_path ON chunks (path);
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(text, tokenize = 'trigram');

-- 가져온 세션 발화. 누가 한 말인지 섞지 않는다. uid는 원래 기록의 줄 id(다시 가져와도 한 번만)
CREATE TABLE IF NOT EXISTS turns (
    id         INTEGER PRIMARY KEY,
    source     TEXT    NOT NULL,
    session_id TEXT    NOT NULL,
    uid        TEXT    NOT NULL,
    at         INTEGER NOT NULL,
    speaker    TEXT    NOT NULL CHECK (speaker IN ('user', 'model')),
    text       TEXT    NOT NULL,
    UNIQUE (source, uid)
);
CREATE VIRTUAL TABLE IF NOT EXISTS turns_fts USING fts5(text, tokenize = 'trigram');

-- 가져온 파일. 같은 해시면 다시 읽지 않는다
CREATE TABLE IF NOT EXISTS imports (
    path        TEXT    PRIMARY KEY,
    hash        TEXT    NOT NULL,
    source      TEXT    NOT NULL,
    session_id  TEXT    NOT NULL,
    project     TEXT    NOT NULL,
    imported_at INTEGER NOT NULL
);
PRAGMA user_version = 3;
