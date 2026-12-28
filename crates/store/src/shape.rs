//! 시험용: 데이터베이스의 모양을 견줄 수 있는 글로. 서재 색인의 시험도 이 파일을 함께 쓴다.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;

/// 표·색인·트리거마다 정의의 조각들. 표에 나중에 더한 칸(`ALTER TABLE`)은 끝에 붙으므로 칸의 차례는 보지 않는다.
/// 칸의 이름, 자료형, 기본값, CHECK가 하나라도 다르면 다르다
pub fn shape(conn: &Connection) -> BTreeMap<String, BTreeSet<String>> {
    let mut st = conn
        .prepare("SELECT type || ' ' || name, sql FROM sqlite_master WHERE sql IS NOT NULL")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .map(|r| r.map(|(name, sql)| (name, pieces(&sql))).unwrap())
        .collect()
}

/// `CREATE TABLE 이름 (가, 나 CHECK (다, 라))` → `가`, `나 CHECK (다, 라)`
fn pieces(sql: &str) -> BTreeSet<String> {
    let lines = sql.lines().map(|l| l.split("--").next().unwrap_or(""));
    let sql = lines.collect::<Vec<_>>().join(" ");
    let tidy = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = sql.split_once('(').and_then(|(_, b)| b.rsplit_once(')'));
    let Some((body, _)) = body.filter(|_| sql.starts_with("CREATE TABLE")) else {
        return BTreeSet::from([tidy(&sql)]);
    };
    let mut depth = 0;
    body.split(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    })
    .map(tidy)
    .collect()
}
