//! 키워드 뽑기. 형태소 분석기 없이 가볍게 한다.
//!
//! - 글자·숫자가 아닌 것으로 자른다.
//! - 한국어 낱말은 끝의 조사를 하나 뗀다("모델은" → "모델"). 남는 것이 두 글자 이상일 때만.
//! - "-다"로 끝나는 서술어와 흔한 기능어("것이", "나와")는 버린다.
//! - 한글은 두 글자 이상, 그 밖은 세 글자 이상만 남긴다. 영어는 소문자로 맞춘다.
//!
//! 틀리는 경우가 있다("가능성이"에서 "이"만 떼지 "가능성"의 뜻까지 보지 않는다). 초점 낱말과
//! 목적 낱말을 비교하는 데는 충분하고, 모자라면 이 모듈만 바꾸면 된다.

use std::collections::HashMap;

/// 긴 것부터 맞춘다
const JOSA: &[&str] = &[
    "에서는",
    "으로는",
    "에게서",
    "까지는",
    "부터는",
    "이라는",
    "이라고",
    "에서",
    "으로",
    "에게",
    "까지",
    "부터",
    "처럼",
    "보다",
    "라는",
    "라고",
    "이나",
    "에는",
    "와는",
    "과는",
    "이며",
    "은",
    "는",
    "이",
    "가",
    "을",
    "를",
    "에",
    "의",
    "도",
    "와",
    "과",
    "로",
    "만",
    "나",
];

const STOP_KO: &[&str] = &[
    "그리고",
    "하지만",
    "그러나",
    "그래서",
    "또는",
    "또한",
    "때문",
    "경우",
    "위해",
    "대한",
    "통해",
    "이런",
    "그런",
    "저런",
    "우리",
    "이것",
    "그것",
    "저것",
    "있는",
    "없는",
    "같은",
    "다른",
    "하는",
    "되는",
    "어떤",
    "모든",
    "여러",
    "정도",
    "이후",
    "이전",
    "먼저",
    "가장",
    "매우",
    "아주",
    "이번",
    "지금",
    "여기",
    "거기",
    "무엇",
    "어떻게",
    "왜냐하면",
    "있고",
    "없고",
    "하고",
    "된",
    "한",
    // 조사를 떼면 한 글자가 남아 그대로 남는 꼴
    "나는",
    "나도",
    "나를",
    "나의",
    "나와",
    "나만",
    "내가",
    "내게",
    "저는",
    "저를",
    "저의",
    "제가",
    "너는",
    "너를",
    "네가",
    "그는",
    "그가",
    "그를",
    "그의",
    "누가",
    "누구",
    "언제",
    "어디",
    "하나",
    "그때",
    "이때",
    "이제",
    "아직",
    "이미",
    "다시",
    "계속",
    "함께",
    "모두",
    "너무",
    "조금",
    "많이",
    "많은",
    "거의",
    "가끔",
    "자꾸",
    "바로",
    "그냥",
    "이렇게",
    "그렇게",
    "혹은",
    "만약",
    "대해",
    "관한",
    "위한",
    "따라",
    "아니라",
    "아닌",
    "하면",
    "해서",
    "하지",
    "않고",
    "않는",
    "않은",
    "있을",
    "있던",
    "없이",
    "없을",
    "있다",
    "없다",
    "한다",
    "된다",
    "같다",
    "이다",
    "새로",
    "만든",
];

const STOP_EN: &[&str] = &[
    "the", "and", "for", "that", "this", "with", "from", "are", "was", "were", "has", "have",
    "not", "but", "can", "its", "their", "which", "into", "than", "then", "also", "such", "these",
    "those", "been", "being", "will", "would", "should", "could", "there", "about",
];

fn is_hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// 낱말 하나를 키워드 꼴로. 버릴 낱말이면 `None`
pub fn normalize(word: &str) -> Option<String> {
    let w: String = word.chars().flat_map(char::to_lowercase).collect();
    if w.chars().any(is_hangul) {
        let mut w = w.as_str();
        // 서술어("-다", "-요"), 어찌말("-하게"), "것"의 모든 꼴("것이", "것인지")은 버린다
        if w.ends_with('다') || w.ends_with('요') || w.starts_with('것') || w.ends_with("하게")
        {
            return None;
        }
        for j in JOSA {
            if let Some(stem) = w.strip_suffix(j)
                && stem.chars().count() >= 2
            {
                w = stem;
                break;
            }
        }
        if w.chars().count() < 2 || STOP_KO.contains(&w) {
            return None;
        }
        Some(w.to_string())
    } else {
        if w.chars().count() < 3
            || w.chars().all(|c| c.is_numeric())
            || STOP_EN.contains(&w.as_str())
        {
            return None;
        }
        Some(w)
    }
}

/// 글의 키워드를 나온 차례대로(겹침 포함)
pub fn keywords(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter_map(normalize)
        .collect()
}

/// 많이 나온 키워드 `n`개. 같으면 나중에 나온 것(지금 쓰는 쪽)이 앞
pub fn top(text: &str, n: usize) -> Vec<String> {
    let mut seen: HashMap<String, (usize, usize)> = HashMap::new();
    for (i, k) in keywords(text).into_iter().enumerate() {
        let e = seen.entry(k).or_insert((0, 0));
        e.0 += 1;
        e.1 = i;
    }
    let mut v: Vec<(String, (usize, usize))> = seen.into_iter().collect();
    v.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(b.1.1.cmp(&a.1.1)));
    v.into_iter().take(n).map(|(k, _)| k).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_one_josa() {
        assert_eq!(normalize("모델은").as_deref(), Some("모델"));
        assert_eq!(normalize("인코딩에서").as_deref(), Some("인코딩"));
        assert_eq!(normalize("문맥에서는").as_deref(), Some("문맥"));
        // 떼고 남는 게 한 글자면 떼지 않는다
        assert_eq!(normalize("길이").as_deref(), Some("길이"));
    }

    #[test]
    fn drops_predicates_and_function_words() {
        assert_eq!(normalize("찾는다"), None);
        assert_eq!(normalize("그리고"), None);
        assert_eq!(normalize("것"), None);
        for w in [
            "것이",
            "것은",
            "것인지",
            "것으로",
            "나와",
            "내가",
            "나는",
            "아니라",
        ] {
            assert_eq!(normalize(w), None, "{w}");
        }
        // 비슷하게 생긴 이름씨는 남는다
        for w in ["나이", "수도", "제도", "나라"] {
            assert_eq!(normalize(w).as_deref(), Some(w));
        }
        assert_eq!(normalize("the"), None);
        assert_eq!(normalize("2026"), None);
    }

    #[test]
    fn english_is_lowercased() {
        assert_eq!(normalize("Transformer").as_deref(), Some("transformer"));
    }

    #[test]
    fn top_counts_across_josa_forms() {
        let t = "모델은 문맥을 본다. 모델이 문맥에서 앞부분을 놓친다. 모델의 한계다.";
        assert_eq!(top(t, 2), vec!["모델", "문맥"]);
    }
}
