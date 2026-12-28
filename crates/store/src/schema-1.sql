-- 얼려 둔 글 기록의 모양(판 1). **이 파일은 고치지 않는다.** 사용자의 컴퓨터에 이미 있는 파일이 이 모양이다.
-- 시험이 이것으로 만든 파일을 지금 앱으로 열어, 새로 만든 파일과 모양이 같아지는지 본다. 다르면 lib.rs의 `upgrade`에 옮기는 코드를 넣는다.
-- 옮기는 코드를 넣은 판을 내보낸 뒤 또 바꾸게 되면, 그때의 모양을 다음 번호의 파일로 하나 더 얼린다.

CREATE TABLE IF NOT EXISTS events (
    id   INTEGER PRIMARY KEY,
    at   INTEGER NOT NULL,
    kind TEXT    NOT NULL,
    data TEXT    NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS events_kind ON events (kind);
CREATE TRIGGER IF NOT EXISTS events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER IF NOT EXISTS events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;

CREATE TABLE IF NOT EXISTS cards (
    id             TEXT    PRIMARY KEY,
    kind           TEXT    NOT NULL,
    about          TEXT    NOT NULL,
    summary        TEXT    NOT NULL,
    sources        TEXT    NOT NULL DEFAULT '[]',
    keywords       TEXT    NOT NULL DEFAULT '[]',
    anchor_text    TEXT    NOT NULL DEFAULT '',
    status         TEXT    NOT NULL DEFAULT 'new',
    trigger_reason TEXT    NOT NULL DEFAULT '',
    created_at     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS claims (
    sentence_hash TEXT PRIMARY KEY,
    sentence      TEXT NOT NULL,
    hesitation    REAL NOT NULL DEFAULT 0,
    centrality    REAL NOT NULL DEFAULT 0,
    critique      TEXT,
    survived      INTEGER,
    edited_after  INTEGER
);

-- 고정한 결정. 요약 대상이 아니다
CREATE TABLE IF NOT EXISTS pins (
    id   INTEGER PRIMARY KEY,
    at   INTEGER NOT NULL,
    text TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS purpose_versions (
    version INTEGER PRIMARY KEY,
    at      INTEGER NOT NULL,
    raw     TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id             INTEGER PRIMARY KEY,
    started_at     INTEGER NOT NULL,
    ended_at       INTEGER,
    summary        TEXT,
    open_questions TEXT NOT NULL DEFAULT '[]',
    focus          TEXT NOT NULL DEFAULT '[]'
);

-- 작성 출처(내부용). 저장할 때마다 통째로 바꾼다(이벤트가 아니라 지금 본문의 지도다).
-- 요청, 맥락, 모델은 make·made 이벤트에 있고 여기서는 요청 번호(make)로 잇는다
CREATE TABLE IF NOT EXISTS spans (
    start  INTEGER NOT NULL,
    "end"  INTEGER NOT NULL,
    origin TEXT    NOT NULL CHECK (origin IN ('human','ai_write','ai_edit','paste','unknown')),
    make   INTEGER
);

-- spans가 가리키는 본문(저장한 그대로)과 해시. 앱 밖에서 고쳐졌으면 이것과 비교해 다시 맞춘다
CREATE TABLE IF NOT EXISTS span_doc (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    at   INTEGER NOT NULL,
    hash TEXT    NOT NULL,
    text TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS usage (
    day        TEXT    NOT NULL,
    brain      TEXT    NOT NULL,
    model      TEXT    NOT NULL,
    input      INTEGER NOT NULL DEFAULT 0,
    output     INTEGER NOT NULL DEFAULT 0,
    cache_read INTEGER NOT NULL DEFAULT 0,
    searches   INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (day, brain, model)
);

-- 자료원을 부른 횟수(날마다)와 마지막 결과. 검색어는 남기지 않는다
CREATE TABLE IF NOT EXISTS source_calls (
    source   TEXT    NOT NULL,
    day      TEXT    NOT NULL,
    searches INTEGER NOT NULL DEFAULT 0,
    lookups  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (source, day)
);
CREATE TABLE IF NOT EXISTS source_last (
    source TEXT PRIMARY KEY,
    at     INTEGER NOT NULL,
    error  TEXT
);

-- 계속 가져오는 자료원(sources.db에서만 쓴다). started는 기준으로 삼을 첫 목록을 받았는가
CREATE TABLE IF NOT EXISTS feed_state (
    source  TEXT PRIMARY KEY,
    at      INTEGER NOT NULL,
    ok      INTEGER NOT NULL,
    started INTEGER NOT NULL DEFAULT 0
);
-- 본 글. fresh가 0이면 기준이라 열쇠만 남긴다
CREATE TABLE IF NOT EXISTS feed_items (
    source     TEXT    NOT NULL,
    key        TEXT    NOT NULL,
    first_at   INTEGER NOT NULL,
    last_at    INTEGER NOT NULL,
    fresh      INTEGER NOT NULL,
    title      TEXT    NOT NULL DEFAULT '',
    url        TEXT    NOT NULL DEFAULT '',
    text       TEXT    NOT NULL DEFAULT '',
    whole_line INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (source, key)
);

-- 곧 필요할 자료: 두뇌가 예측한 다음 주제. 예측한 때의 문단 열쇠(baseline)로 뒤에 새로 쓴 문단을 가린다
CREATE TABLE IF NOT EXISTS predictions (
    id          INTEGER PRIMARY KEY,
    at          INTEGER NOT NULL,
    topic       TEXT    NOT NULL,
    why         TEXT    NOT NULL DEFAULT '',
    terms       TEXT    NOT NULL DEFAULT '[]',
    baseline    TEXT    NOT NULL DEFAULT '[]',
    model       TEXT    NOT NULL DEFAULT '',
    status      TEXT    NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'hit', 'missed')),
    resolved_at INTEGER
);

CREATE TABLE IF NOT EXISTS blocks (
    id              INTEGER PRIMARY KEY,
    at              INTEGER NOT NULL,
    kind            TEXT    NOT NULL CHECK (kind IN ('chart', 'table', 'quote', 'photo')),
    current_version INTEGER NOT NULL DEFAULT 0,
    caption         TEXT    NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS block_versions (
    block_id INTEGER NOT NULL REFERENCES blocks(id),
    version  INTEGER NOT NULL,
    at       INTEGER NOT NULL,
    model    TEXT    NOT NULL DEFAULT '',
    request  TEXT    NOT NULL,
    path     TEXT    NOT NULL,
    PRIMARY KEY (block_id, version)
);
CREATE TRIGGER IF NOT EXISTS block_versions_no_update BEFORE UPDATE ON block_versions
BEGIN SELECT RAISE(ABORT, 'block versions are kept'); END;
CREATE TRIGGER IF NOT EXISTS block_versions_no_delete BEFORE DELETE ON block_versions
BEGIN SELECT RAISE(ABORT, 'block versions are kept'); END;
