//! 가져오기 전에 키, 토큰, 비밀번호처럼 보이는 글을 지운다.
//!
//! 지운 자리는 `[지움: 종류]`로 남겨 문장이 끊긴 까닭을 알 수 있게 한다. 원래 값은 어디에도 남기지 않는다.
//! 놓치는 것보다 더 지우는 쪽을 고른다(대화 맥락은 몇 글자 잃어도 된다).

use std::sync::LazyLock;

use regex::Regex;

struct Rule {
    what: &'static str,
    re: Regex,
    /// 이 묶음만 지우고 앞(이름 = 같은 것)은 둔다
    group: usize,
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let r = |what, pat: &str, group| Rule {
        what,
        re: Regex::new(pat).expect("규칙"),
        group,
    };
    vec![
        r(
            "개인 키",
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|$)",
            0,
        ),
        r("Anthropic 키", r"sk-ant-[A-Za-z0-9_\-]{8,}", 0),
        r("OpenAI 키", r"\bsk-(proj-|svcacct-)?[A-Za-z0-9_\-]{20,}", 0),
        r(
            "GitHub 토큰",
            r"\b(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})",
            0,
        ),
        r("AWS 키", r"\b(AKIA|ASIA)[0-9A-Z]{16}\b", 0),
        r("Google 키", r"\bAIza[0-9A-Za-z_\-]{30,}", 0),
        r("Slack 토큰", r"\bxox[abposr]-[A-Za-z0-9\-]{10,}", 0),
        r("Stripe 키", r"\b[rs]k_(live|test)_[A-Za-z0-9]{16,}", 0),
        r(
            "JWT",
            r"\beyJ[A-Za-z0-9_\-]{8,}\.eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}",
            0,
        ),
        r(
            "토큰",
            r"(?i)\b(bearer|basic)\s+[A-Za-z0-9_\-\.=+/]{16,}",
            0,
        ),
        // 주소 안의 사용자:비밀번호@
        r(
            "비밀번호",
            r"(?i)\b[a-z][a-z0-9+.\-]*://[^\s:/@]+:([^\s@/]+)@",
            1,
        ),
        // 이름 = 값, 이름: 값 (password, secret, token, api_key 등)
        r(
            "비밀",
            r#"(?i)\b[A-Za-z0-9_\-]*(password|passwd|pwd|secret|token|api[_\-]?key|access[_\-]?key|private[_\-]?key|client[_\-]?secret)[A-Za-z0-9_\-]*["']?\s*[:=]\s*["']?([^\s"',;]{6,})"#,
            2,
        ),
    ]
});

/// 지운 글과 지운 곳 수
pub fn scrub(text: &str) -> (String, usize) {
    let mut out = text.to_string();
    let mut n = 0;
    for rule in RULES.iter() {
        let mut next = String::with_capacity(out.len());
        let mut last = 0;
        for caps in rule.re.captures_iter(&out) {
            let Some(m) = caps.get(rule.group) else {
                continue;
            };
            // 이미 지운 자리는 다시 세지 않는다
            if m.as_str().starts_with("[지움") {
                continue;
            }
            next.push_str(&out[last..m.start()]);
            next.push_str(&format!("[지움: {}]", rule.what));
            last = m.end();
            n += 1;
        }
        next.push_str(&out[last..]);
        out = next;
    }
    (out, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_keys_tokens_and_passwords() {
        let cases = [
            (
                "키는 sk-ant-api03-AbCdEf0123456789_xyz 입니다",
                "sk-ant-api03",
            ),
            (
                "export OPENAI_API_KEY=sk-proj-abcdefghijklmnopqrstuvwx12",
                "sk-proj",
            ),
            ("ghp_abcdefghijklmnopqrstuvwxyz0123 로 push", "ghp_"),
            ("AKIAIOSFODNN7EXAMPLE", "AKIA"),
            (
                "Authorization: Bearer abcdef0123456789abcdef",
                "abcdef0123456789",
            ),
            ("postgres://admin:hunter2pass@db:5432/x", "hunter2pass"),
            ("DB_PASSWORD=\"correct horse\"", "correct"),
            ("password: s3cr3t!!", "s3cr3t"),
            ("\"client_secret\": \"abcd1234efgh\"", "abcd1234efgh"),
            (
                "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk\n-----END OPENSSH PRIVATE KEY-----",
                "b3BlbnNzaC1rZXk",
            ),
            (
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
                "eyJhbGci",
            ),
        ];
        for (raw, secret) in cases {
            let (out, n) = scrub(raw);
            assert!(n >= 1, "{raw} → {out}");
            assert!(!out.contains(secret), "{raw} → {out}");
            assert!(out.contains("[지움"), "{out}");
        }
    }

    #[test]
    fn keeps_ordinary_writing() {
        for t in [
            "토큰 수가 늘면 비용이 는다. password 칸은 비워 두었다.",
            "위치 인코딩(positional encoding)은 순서를 알려준다.",
            "https://example.org/paper?id=12 를 보라",
            "secret: no",
            "모델 claude-opus-5-5와 sk 단어",
        ] {
            assert_eq!(scrub(t), (t.to_string(), 0), "{t}");
        }
    }

    #[test]
    fn keeps_the_name_and_counts_once() {
        let (out, n) = scrub("API_KEY=sk-ant-api03-AbCdEf0123456789");
        assert_eq!(out, "API_KEY=[지움: Anthropic 키]");
        assert_eq!(n, 1);
    }
}
