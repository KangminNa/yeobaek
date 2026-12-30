//! 작성 기록: 글마다 붙이는 "쓴 기간, 원문을 확인한 출처, 든 토큰".
//!
//! 증명이 아니라 쓴 사람의 컴퓨터에서 센 값이다. 페이지에도 그렇게 적는다.
//! 타이핑 간격, 지운 글, 사람과 AI가 쓴 몫은 넣지 않는다.

use std::collections::HashSet;

use jiff::tz::TimeZone;
use yeobaek_brain::seen_key;
use yeobaek_core::doc::{self, Span};
use yeobaek_store::kind;

use crate::cite::web;
use crate::convert::cites;
use crate::session::{Session, err};
use crate::spent::SpentView;

/// 이만큼 쉬었다 다시 쓰면 따로 앉은 것으로 센다
const BREAK_MS: u64 = 30 * 60 * 1000;

/// 페이지에 보일 한 줄: 이름, 값, 덧붙일 것
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Line {
    pub name: &'static str,
    pub value: String,
    pub parts: Vec<String>,
}

/// 언제부터 언제까지, 며칠, 몇 번에 나누어
fn process(times: &[u64], tz: &TimeZone) -> Option<Line> {
    let day = |ms: &u64| {
        let t = jiff::Timestamp::from_millisecond(i64::try_from(*ms).ok()?).ok()?;
        Some(t.to_zoned(tz.clone()).date())
    };
    let mut days: Vec<_> = times.iter().filter_map(day).collect();
    days.dedup();
    let (first, last) = (days.first()?, days.last()?);
    let sat = 1 + times
        .windows(2)
        .filter(|w| w[1].saturating_sub(w[0]) >= BREAK_MS)
        .count();
    let full = |d: &jiff::civil::Date| format!("{}년 {}월 {}일", d.year(), d.month(), d.day());
    let value = if first == last {
        format!("{} 하루", full(first))
    } else {
        let to = if first.year() == last.year() {
            format!("{}월 {}일", last.month(), last.day())
        } else {
            full(last)
        };
        format!("{}부터 {to}까지, 그 가운데 {}일", full(first), days.len())
    };
    let parts = if sat > 1 {
        vec![format!("{sat}번에 나누어 썼습니다")]
    } else {
        vec![]
    };
    Some(Line {
        name: "쓴 기간",
        value,
        parts,
    })
}

/// 9,870 · 1.2만 · 82만 · 1.3억 (화면의 `tokens`와 같게)
pub(super) fn tokens(n: u64) -> String {
    let short = |v: u64, base: u64, unit: &str| {
        let whole = v / base;
        let tenth = v % base / (base / 10);
        if whole < 10 && tenth > 0 {
            format!("{whole}.{tenth}{unit}")
        } else {
            format!("{}{unit}", comma(whole))
        }
    };
    match n {
        0..10_000 => comma(n),
        10_000..100_000_000 => short(n, 10_000, "만"),
        _ => short(n, 100_000_000, "억"),
    }
}

fn comma(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn spent(v: &SpentView) -> Line {
    let name = "AI에 쓴 토큰";
    if v.total == 0 && v.cached == 0 && v.rows.is_empty() {
        return Line {
            name,
            value: "없음".into(),
            parts: vec!["이 글에 AI를 부른 기록이 없습니다".into()],
        };
    }
    let job = |j: &str| match j {
        "collect" => "자료 찾기",
        "review" => "검토",
        "suggest" => "추천 글",
        "chat" => "대화",
        "make" => "AI에게 쓰기",
        "block" => "표와 그림",
        "read" => "독자의 눈으로",
        _ => "그 밖",
    };
    // 저절로 부른 것과 눌러서 부른 것을 합친다
    let mut sums: Vec<(&str, u64)> = vec![];
    for (j, n) in v
        .rows
        .iter()
        .map(|r| (job(&r.job), r.tokens))
        .chain([("그 밖", v.before)])
    {
        match sums.iter_mut().find(|(k, _)| *k == j) {
            Some((_, sum)) => *sum += n,
            None => sums.push((j, n)),
        }
    }
    sums.retain(|(_, n)| *n > 0);
    sums.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    Line {
        name,
        value: tokens(v.total),
        parts: sums
            .into_iter()
            .map(|(j, n)| format!("{j} {}", tokens(n)))
            .collect(),
    }
}

/// 출처 줄의 웹 주소
fn address(item: &str) -> Option<String> {
    doc::spans(item).into_iter().rev().find_map(|s| match s {
        Span::Url(u) | Span::Link(_, u) if web(&u) => Some(u),
        _ => None,
    })
}

impl Session {
    /// 고른 것만. 셀 것이 없으면 그 줄은 없다
    pub(super) fn writing_record(
        &self,
        pick: &super::Pick,
        tz: &TimeZone,
    ) -> Result<Vec<Line>, String> {
        let mut out = Vec::new();
        if pick.process {
            let times = self.store.event_times(kind::EDIT).map_err(err)?;
            out.extend(process(&times, tz));
        }
        if pick.sources {
            out.extend(self.checked_sources()?);
        }
        if pick.tokens {
            out.push(spent(&self.spent_view()?));
        }
        Ok(out)
    }

    /// 본문에서 번호로 부른 웹 출처와, 그 가운데 여백이 원문에서 인용한 구절을 찾은 것
    fn checked_sources(&self) -> Result<Option<Line>, String> {
        let text = self.tracker.doc();
        let made = self.prov.makes_by_line(text);
        let cited: HashSet<String> = cites::read(text, &made)
            .cites
            .into_iter()
            .filter_map(|(_, items)| items)
            .flatten()
            .filter_map(|i| Some(seen_key(&address(&i)?)))
            .collect();
        if cited.is_empty() {
            return Ok(None);
        }
        let mut checked: HashSet<String> = self
            .all_cards()?
            .into_iter()
            .flat_map(|c| c.sources)
            .filter(|s| s.quote.as_deref().is_some_and(|q| !q.trim().is_empty()))
            .map(|s| seen_key(&s.locator))
            .collect();
        // 써줘가 단 출처도 확인을 지난 것만 기록에 남아 있다
        for row in self
            .store
            .recent_events(&[kind::MADE], 10_000)
            .map_err(err)?
        {
            let data: serde_json::Value = serde_json::from_str(&row.data).unwrap_or_default();
            let urls = data["sources"].as_array().into_iter().flatten();
            checked.extend(urls.filter_map(|s| s["url"].as_str()).map(seen_key));
        }
        let ok = cited.intersection(&checked).count();
        Ok(Some(Line {
            name: "출처",
            value: format!("{}개", cited.len()),
            parts: match ok {
                0 => vec![],
                n => {
                    let n = if n == cited.len() {
                        "모두".into()
                    } else {
                        format!("{n}개는")
                    };
                    vec![format!(
                        "{n} 여백이 그 주소의 원문에서 인용한 구절을 찾아 확인했습니다"
                    )]
                }
            },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spent::SpentLine;

    #[test]
    fn days_and_sittings() {
        const H: u64 = 3_600_000;
        // 2026-12-20 00:00 UTC
        let t0 = 1_797_724_800_000;
        assert_eq!(process(&[], &TimeZone::UTC), None);
        let one = process(&[t0, t0 + 1000, t0 + 20 * 60_000], &TimeZone::UTC).unwrap();
        assert_eq!(
            (one.value.as_str(), one.parts.len()),
            ("2026년 12월 20일 하루", 0)
        );
        let many = [t0, t0 + H, t0 + 26 * H, t0 + 15 * 24 * H];
        let l = process(&many, &TimeZone::UTC).unwrap();
        assert_eq!(
            l.value,
            "2026년 12월 20일부터 2027년 1월 4일까지, 그 가운데 3일"
        );
        assert_eq!(l.parts, ["4번에 나누어 썼습니다"]);
        // 날은 쓴 사람의 시간대로 센다
        let seoul = TimeZone::fixed(jiff::tz::offset(9));
        let l = process(&[t0 + 14 * H, t0 + 15 * H], &seoul).unwrap();
        assert_eq!(l.value, "2026년 12월 20일부터 12월 21일까지, 그 가운데 2일");
    }

    #[test]
    fn tokens_read_like_the_screen() {
        for (n, s) in [
            (0, "0"),
            (9_870, "9,870"),
            (12_345, "1.2만"),
            (20_000, "2만"),
            (820_000, "82만"),
            (12_345_678, "1,234만"),
            (130_000_000, "1.3억"),
        ] {
            assert_eq!(tokens(n), s);
        }
    }

    #[test]
    fn spent_adds_auto_and_asked_without_a_share() {
        let row = |job: &str, auto, tokens| SpentLine {
            job: job.into(),
            auto,
            calls: 1,
            failed: 0,
            tokens,
        };
        let v = SpentView {
            total: 61_000,
            cached: 5,
            rows: vec![
                row("chat", false, 10_000),
                row("suggest", true, 30_000),
                row("suggest", false, 20_000),
            ],
            before: 1_000,
        };
        let l = spent(&v);
        assert_eq!(l.value, "6.1만");
        assert_eq!(l.parts, ["추천 글 5만", "대화 1만", "그 밖 1,000"]);
    }
}
