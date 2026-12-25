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
    /// 묶음의 글이 이 꼴일 때만 지운다
    only: fn(&str) -> bool,
}

fn any(_: &str) -> bool {
    true
}

/// 글자와 숫자가 섞였다(낱말이나 개수가 아니다)
fn mixed(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_digit()) && s.bytes().any(|b| b.is_ascii_alphabetic())
}

/// 비밀번호로 볼 값: 숫자나 기호가 있다. 글자뿐인 낱말("비밀번호는 password 칸에")과 주소는 아니다
fn password(s: &str) -> bool {
    !s.starts_with("http")
        && s.bytes()
            .any(|b| b.is_ascii_digit() || b"!@#$%^&*".contains(&b))
}

/// 이름과 값 사이: 조사, 따옴표와 별표, `:` `=` `→` 표의 `|` 괄호, 줄바꿈
const GAP: &str = r#"(?:\s?값)?["'`*]*(?:는|은|이|가|를|을)?\s*[:=→|(]?\s*["'`*]*"#;

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let when = |what, pat: &str, group, only| Rule {
        what,
        re: Regex::new(&pat.replace("GAP", GAP)).expect("규칙"),
        group,
        only,
    };
    let r = |what, pat: &str, group| when(what, pat, group, any);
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
        // 머리글로 알아보는 것: npm, Hugging Face, Groq, GitLab, Notion, Supabase, Google, Telegram
        r(
            "토큰",
            r"\b(npm_[A-Za-z0-9]{30,}|hf_[A-Za-z0-9]{30,}|gsk_[A-Za-z0-9]{40,}|glpat-[A-Za-z0-9_\-]{20,}|ntn_[A-Za-z0-9]{40,}|secret_[A-Za-z0-9]{40,}|sbp_[a-f0-9]{40}|GOCSPX-[A-Za-z0-9_\-]{20,}|ya29\.[A-Za-z0-9_\-]{20,}|\d{8,10}:AA[A-Za-z0-9_\-]{32,})",
            0,
        ),
        r(
            "Slack 웹훅",
            r"hooks\.slack\.com/services/([A-Za-z0-9/]{20,})",
            1,
        ),
        // 주소의 물음표 뒤: serviceKey=, crtfc_key=, authKey=, appid= 등
        when(
            "키",
            r#"(?i)[?&][a-z_\-]*(?:key|appid|app_id|client_id|token|secret|auth)=([^&\s"'<>]{8,})"#,
            1,
            mixed,
        ),
        // DB_PASS=, SERVICE_KEY=
        when(
            "비밀",
            r#"\b[A-Z][A-Z0-9_]*(?:PASS|PW|KEY|AUTH)\s*=\s*["']?([^\s"',;]{6,})"#,
            1,
            password,
        ),
        // 한국어로 적은 것: 비밀번호는 …, 비번: …
        when(
            "비밀번호",
            r"(?:비밀\s?번호|비번|패스워드|암호)GAP([A-Za-z0-9!@#$%^&*_][!-~]{3,})",
            1,
            password,
        ),
        // 영어 이름은 조사나 기호가 있을 때만: password는 …, pw: …
        when(
            "비밀번호",
            r#"(?i)\b(?:password|passwd|pwd|pw)(?:\s+is\s|["'`*]*(?:는|은|이|가|를|을|\s?[:=]))\s*["'`*]*([a-z0-9!@#$%^&*_][!-~]{3,})"#,
            1,
            password,
        ),
        when(
            "키",
            r"(?i)(?:인증\s?키|서비스\s?키|발급\s?키|비밀\s?키|(?:api|시크릿|액세스|엑세스)\s?키|(?:api|access|secret)[ _\-]?key|시크릿|토큰)GAP([a-z0-9+/=_%.\-]{12,})",
            1,
            mixed,
        ),
        // "내 키는 …": 이름이 흐릿하니 값이 길 때만
        when("키", r"키GAP([A-Za-z0-9_\-]{20,})", 1, mixed),
        when(
            "비밀번호",
            r#"\bcurl\b[^\n]*?\s-u\s*["']?[^\s:"']+:([^\s"']{4,})"#,
            1,
            any,
        ),
        when(
            "비밀번호",
            r#"\bmysql(?:dump)?\b[^\n]*?\s-p([^\s"']{4,})"#,
            1,
            any,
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
            if m.as_str().starts_with("[지움") || !(rule.only)(m.as_str()) {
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

    /// 값은 모두 가짜
    #[test]
    fn scrubs_what_koreans_write_and_url_keys() {
        const PW: &str = "Hunter2pass!";
        const KEY: &str = "AbCdEf0123456789ZZ";
        const LONG: &str = "0123456789AbCdEf0123456789AbCdEf0123456789AbCdEf";
        for raw in [
            "비밀번호: PW",
            "관리자 비밀번호는 PW 야",
            "비밀 번호가 PW인데",
            "비번 PW 로 들어가",
            "암호=PW",
            "**비밀번호**: `PW`",
            r#"{"비밀번호": "PW"}"#,
            "| 비밀번호 | PW |",
            "아이디 admin\n비밀번호\nPW",
            "password는 PW 이야",
            "pw: PW",
            "my password is PW",
            "DB_PASS=PW",
            "mysql -u root -pPW db",
            "curl -u admin:PW https://x.kr",
            "인증키는 KEY 이고",
            "서비스키: KEY",
            "api key는 KEY",
            "토큰 값은 KEY",
            "액세스 키 → KEY",
            "내 키는 KEYKEY 야",
            "https://apis.data.go.kr/x?serviceKey=KEY&page=1",
            "https://opendart.fss.or.kr/api/list.json?crtfc_key=KEY",
            "https://api.openweathermap.org/data?q=Seoul&appid=KEY",
            "https://hooks.slack.com/services/T00000000/KEY",
            "npm_LONG",
            "hf_LONG",
            "gsk_LONG",
            "glpat-LONG",
            "ntn_LONG",
            "secret_LONG",
            "GOCSPX-LONG",
            "110201543:AALONG",
        ] {
            let raw = raw
                .replace("PW", PW)
                .replace("KEY", KEY)
                .replace("LONG", LONG);
            let (out, n) = scrub(&raw);
            assert_eq!(n, 1, "{raw} → {out}");
            for value in [PW, KEY, LONG] {
                assert!(!out.contains(value), "{raw} → {out}");
            }
            assert_eq!(scrub(&out), (out.clone(), 0), "두 번 지워도 같다");
        }
        assert!(!scrub("비밀번호는 1234야").0.contains("1234"));
    }

    #[test]
    fn keeps_ordinary_writing() {
        for t in [
            "토큰 수가 늘면 비용이 는다. password 칸은 비워 두었다.",
            "위치 인코딩(positional encoding)은 순서를 알려준다.",
            "https://example.org/paper?id=12 를 보라",
            "secret: no",
            "모델 claude-opus-5-5와 sk 단어",
            "비밀번호는 여덟 자 이상으로 정한다. 비밀번호는 password 칸에 넣는다",
            "비밀번호는 8자리다. 비번을 잊으면 다시 만든다",
            "암호 기술의 역사는 길다. 암호화는 AES256을 쓴다",
            "토큰 200000개를 썼다. 토큰이 128k를 넘으면 줄인다",
            "인증키 발급은 https://www.data.go.kr/page2 에서 한다",
            "API 키 없이 로그인된 Claude Code CLI를 쓴다. API 키는 sk-ant- 로 시작한다",
            "https://example.org/list?page=2&keyword=서울2024&sort=desc",
            "https://doi.org/10.1145/3292500.3330701 를 보라",
            "커밋 d7ea7a4b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f 에서 고쳤다",
            "my password is safe. 비밀번호 재설정(password reset) 화면",
            "세션 9f1c2d3e-4b5a-6789-abcd-ef0123456789",
            "키 180에 몸무게 70. 기본 키는 user_id다",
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
