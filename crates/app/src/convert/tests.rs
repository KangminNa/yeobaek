//! 변환의 시험. 형식마다 바꾼 결과를 다시 읽어 원문과 견준다.

use yeobaek_brain::block::{BlockSource, Image, Quote};

use unicode_normalization::UnicodeNormalization;

use super::*;

fn picture(as_: image::ImageFormat) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(40, 30)
        .write_to(&mut out, as_)
        .unwrap();
    out.into_inner()
}
fn png() -> Vec<u8> {
    picture(image::ImageFormat::Png)
}

fn blocks() -> HashMap<i64, BlockIn> {
    let source = |title: &str, locator: &str| BlockSource {
        title: title.into(),
        locator: locator.into(),
    };
    let row = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
    HashMap::from([
        (
            1,
            BlockIn {
                kind: BlockKind::Table,
                caption: "그늘과 햇볕의 기온".into(),
                data: Some(BlockData {
                    kind: BlockKind::Table,
                    title: "모델이 지은 제목".into(),
                    columns: row("곳", "기온 | °C"),
                    rows: vec![row("그늘", "27.1"), row("<b>햇볕</b>", "29.4")],
                    sources: vec![source("기온 조사", "https://t.example/a_b?x=1&y=2")],
                    ..Default::default()
                }),
                picture: None,
            },
        ),
        (
            2,
            BlockIn {
                kind: BlockKind::Photo,
                caption: String::new(),
                data: Some(BlockData {
                    kind: BlockKind::Photo,
                    image: Some(Image {
                        model: "openai/그림".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                picture: Some(png()),
            },
        ),
        (
            3,
            BlockIn {
                kind: BlockKind::Quote,
                data: Some(BlockData {
                    kind: BlockKind::Quote,
                    quote: Some(Quote {
                        text: "나무는 도시의 에어컨이다.".into(),
                        source: 1,
                    }),
                    sources: vec![source("조경 자료.pdf", "자료/비밀 폴더/조경 자료.pdf#3")],
                    ..Default::default()
                }),
                ..Default::default()
            },
        ),
        (4, BlockIn::default()),
    ])
}

/// 표시로 읽히기 쉬운 글자를 일부러 섞은 글
const BODY: &str = "# 여름 #1 #\n\n우리 동네 느티나무가 베였다. *별표*와 _밑줄_, `코드`, <script>alert(1)</script> & 그리고 A&amp;B.\n\
        1. 이 줄은 번호로 시작한다.\n+ 더하기로 시작한다. ~~취소~~ $x$ | 막대\n\n\
        그늘은 시원하다[1]. 비용도 적다[2][1]. [확인 필요] 자세히는 https://a.example/x_y를 보라.\n\n\
        [1] 그늘 연구, https://ref.example/shade\n[2] 비용 연구, https://ref.example/cost\n\n\
        [[블록 1]]\n- 첫째 *항목*\n- 둘째\n[[블록 2]]\n\n\
        둘째 글이다[1]. 첫 연구를 다시 부른다[2, 3]. 없는 번호[9].\n    들여 쓴   줄이다. 이모지 🌳와 'quote' \"q\".\n---\n===\n\n\
        ## 출처\n\n[1] 새 연구, https://ref.example/new\n[2] 그늘 연구, https://ref.example/shade/\n[3] 안 겹치는 책\n\n\
        [[블록 3]]\n[[블록 4]]\n[[블록 77]]";

#[test]
fn both_formats_keep_every_sentence() {
    for format in [Format::Html, Format::Markdown] {
        let (v, files) = convert(
            BODY,
            "제목 *하나* <둘>",
            format,
            &PaperInfo::default(),
            &blocks(),
            &[],
        )
        .unwrap();
        assert_eq!(
            v.audit.changed, 0,
            "{format:?} {:?}\n{}",
            v.audit.examples, v.source
        );
        assert!(v.audit.sentences >= 15);
        assert_eq!(files[0], ("image-1.png".to_string(), png()));
        assert_eq!(files.len(), 2);
        assert!(!v.preview.contains("<script"), "글은 태그가 되지 않는다");
        assert!(v.preview.contains("data:image/png;base64,"));
        assert!(!v.source.contains("data:"));
        for (no, why) in [
            ("비밀 폴더", "이 컴퓨터의 경로"),
            ("모델이 지은 제목", "블록 제목"),
        ] {
            assert!(!v.source.contains(no), "{why}");
        }
        assert!(v.source.contains("AI가 만든 그림 · openai/그림"));
    }
}

#[test]
fn scattered_lists_become_one_numbered_by_first_use() {
    let (v, _) = convert(
        BODY,
        "제목",
        Format::Html,
        &PaperInfo::default(),
        &blocks(),
        &[],
    )
    .unwrap();
    let s = &v.source;
    assert!(s.contains("시원하다[1]. 비용도 적다[2][1]."), "{s}");
    // 둘째 글: 새 연구는 3, 그늘 연구는 이미 1, 책은 4. 없는 번호는 그대로
    assert!(s.contains("둘째 글이다[3]. 첫 연구를 다시 부른다[1, 4]. 없는 번호[9]."));
    let refs = s.split("<h2>출처</h2>").nth(1).expect("사용자가 적은 제목");
    let at = |t: &str| refs.find(t).unwrap_or_else(|| panic!("{t}: {refs}"));
    assert!(at("그늘 연구") < at("비용 연구") && at("비용 연구") < at("새 연구"));
    assert_eq!(refs.matches("<li>").count(), 4);
    let all = |v: &[String]| v.join("\n");
    assert!(all(&v.changes).contains("출처 목록 2개(5줄)를 글 끝의 하나(4줄)로"));
    assert!(all(&v.changes).contains("출처 번호 2곳"));
    let blanks = all(&v.blanks);
    for t in [
        "그림 1(블록 2): 캡션",
        "블록 4: 아직 비어",
        "블록 77: 이 글에 없는",
        "맞는 출처가 없습니다: 둘째 글이다",
        "비용도 적다[2][1]. [확인 필요]",
    ] {
        assert!(blanks.contains(t), "{t}\n{blanks}");
    }
}

/// 표시 글자를 마구 섞은 글
fn messy(seed: u64, rounds: usize) -> Vec<String> {
    const BITS: &[&str] = &[
        "*",
        "**",
        "_",
        "`",
        "``",
        "\n```\n",
        "\n```\n",
        "\n````rust\n",
        "](https://a.kr/x_(y)&copy;?a=1&b=*)",
        "[글](https://b.kr/한글)",
        "#",
        "# ",
        "- ",
        "+ ",
        "1. ",
        "2) ",
        ">",
        "\n> ",
        "\n>\n",
        "**글(말)**",
        "`a[1]`",
        "<b>",
        "</p>",
        "<!--",
        "-->",
        "&amp;",
        "&",
        "[",
        "]",
        "(",
        ")",
        "![",
        "](x)",
        "[1]",
        "[^1]",
        "[x]",
        "|",
        "---",
        "===",
        "~",
        "~~~",
        ":",
        "\\",
        "\\*",
        "$",
        "!",
        "^",
        "\"",
        "'",
        "http://a.kr/_x_*",
        "https://b.kr/(q)?a=1&b=2",
        "www.c.kr",
        "a@b.kr",
        "한글",
        "나무",
        "말이다.",
        " ",
        "  ",
        "    ",
        "\t",
        "\n",
        "\n",
        "\n\n",
        "x",
        "0",
        "\u{a0}",
        "🌳",
        "&#42;",
        "\\n",
    ];
    let mut seed = seed;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    (0..rounds)
        .map(|_| (0..next(24) + 1).map(|_| BITS[next(BITS.len())]).collect())
        .collect()
}

/// 글자 그대로 나가는가
fn literal(texts: Vec<String>, formats: &[Format]) {
    for text in texts {
        for &format in formats {
            let (v, _) = convert(
                &text,
                "제목",
                format,
                &PaperInfo::default(),
                &HashMap::new(),
                &[],
            )
            .unwrap();
            assert_eq!(
                v.audit.changed, 0,
                "{format:?}\n{text:?}\n{:?}\n{}",
                v.audit.examples, v.source
            );
        }
    }
}

#[test]
fn random_markup_stays_literal_in_blogs() {
    literal(messy(7, 4000), &[Format::Html, Format::Markdown]);
}

#[test]
fn random_markup_stays_literal_in_word() {
    literal(messy(8, 1000), &[Format::Docx]);
}

/// 이모지는 글꼴이 있는 컴퓨터에서만 된다
#[test]
fn random_markup_stays_literal_in_pdf() {
    let texts = messy(9, 60).iter().map(|t| t.replace('🌳', "")).collect();
    literal(texts, &[Format::Pdf]);
}

/// 확인이 정말로 잡는가: 결과를 일부러 망가뜨린다
#[test]
fn audit_catches_changes() {
    let text = "첫 문장이다. 둘째 문장이다.\n\n셋째 문단이다[1].\n\n넷째다.";
    let own = own_lines(text, &doc::parse(text));
    let good = html(&build(text, &HashMap::new(), &[], Format::Html).out, |_| {
        String::new()
    });
    let run = |h: &str| audit(&own, 9, &[], &visible_lines(h));
    assert_eq!((run(&good).changed, run(&good).sentences), (0, 4));
    assert_eq!(run(&good.replace("[1]", "[7]")).changed, 0, "번호는 바뀐다");
    assert!(run(&good.replace("둘째", "두번째")).changed > 0);
    assert!(run(&good.replace("<p>넷째다.</p>", "")).changed > 0);
    assert!(run(&format!("{good}<p>덧붙인 말.</p>")).changed > 0);
    assert!(run(&good.replace("셋째 문단이다", "")).changed > 0);
    let swapped = good
        .replace("셋째", "X")
        .replace("넷째다", "셋째 문단이다[1]")
        .replace("X 문단이다[1]", "넷째다");
    assert!(run(&swapped).changed > 0, "차례도 본다");
}

#[test]
fn saves_beside_the_doc_without_overwriting() {
    let dir = std::env::temp_dir().join(format!("yeobaek-convert-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("나무 이야기");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("본문.txt");
    std::fs::write(&path, "첫 문장이다.\n").unwrap();
    let (mut s, _) = Session::open(&path).unwrap();
    assert_eq!(s.default_title(), "나무 이야기");
    let mut ask = ConvertAsk {
        format: Format::Markdown,
        title: s.default_title(),
        charts: HashMap::new(),
        paper: None,
        save: false,
    };
    let go = |s: &mut Session, ask: &ConvertAsk| {
        let made = s.convert_job(ask).unwrap().run().unwrap();
        if ask.save {
            s.save_converted(made, 2).unwrap()
        } else {
            made.view
        }
    };
    assert!(go(&mut s, &ask).saved.is_none());
    assert!(!folder.join("변환").exists(), "미리보기는 쓰지 않는다");
    ask.save = true;
    go(&mut s, &ask);
    let first = folder.join("변환/블로그-마크다운/글.md");
    std::fs::write(&first, "내가 고침").unwrap();
    go(&mut s, &ask);
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "내가 고침");
    let second = std::fs::read_to_string(folder.join("변환/블로그-마크다운-2/글.md")).unwrap();
    assert_eq!(second, "# 나무 이야기\n\n첫 문장이다.\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "첫 문장이다.\n");

    // 다른 이름의 글은 제 폴더에
    let other = folder.join("둘째.txt");
    std::fs::write(&other, "다른 글.\n").unwrap();
    let (mut s, _) = Session::open(&other).unwrap();
    assert_eq!(s.default_title(), "둘째");
    go(&mut s, &ask);
    assert!(folder.join("변환/둘째/블로그-마크다운/글.md").is_file());

    // 폴더 이름을 바꿨으면 옛 이름으로 새로 만들지 않는다
    let made = s.convert_job(&ask).unwrap().run().unwrap();
    std::fs::rename(&folder, dir.join("새 이름")).unwrap();
    assert!(s.save_converted(made, 3).is_err());
    assert!(!folder.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

fn pdf_text(files: &Files) -> String {
    use yeobaek_library::extract::{Kind, extract};
    let pages = extract(Kind::Pdf, &files[0].1).unwrap();
    pages
        .into_iter()
        .map(|p| p.text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn paper_formats_keep_every_sentence() {
    // 이모지는 글꼴이 있는 컴퓨터에서만 되므로 뺀다. 풀어쓴 한글(맥에서 붙여 넣은 글에 흔하다)도 같은 글자다
    let nfd: String = "풀어쓴 한글이다.".nfd().collect();
    let body = format!("{nfd}\n\n{}", BODY.replace('🌳', ""));
    let (v, files) = convert(
        &body,
        "제목 *하나* <둘>",
        Format::Pdf,
        &PaperInfo::default(),
        &blocks(),
        &[],
    )
    .unwrap();
    assert_eq!(
        v.audit.changed,
        0,
        "{:?}\n{}",
        v.audit.examples,
        pdf_text(&files)
    );
    assert!(files[0].1.starts_with(b"%PDF"));
    assert!(v.preview.contains("alt=\"1쪽\""));
    assert!(v.source.is_empty() && v.rich.is_empty());

    let (v, files) = convert(
        BODY,
        "제목 *하나* <둘>",
        Format::Docx,
        &PaperInfo::default(),
        &blocks(),
        &[],
    )
    .unwrap();
    assert_eq!(v.audit.changed, 0, "{:?}", v.audit.examples);
    let all = docx::read_lines(&files[0].1).unwrap().join("\n");
    assert!(all.contains("그림 1") && all.contains("AI가 만든 그림 · openai/그림"));
    assert!(!all.contains("비밀 폴더") && !all.contains("모델이 지은 제목"));
}

#[test]
fn stream_audit_catches_changes() {
    let own = own_lines("첫 문장이다[1, 2]. 둘째다.\n가 나\n셋째 1", &[]);
    let added: Vec<String> = ["가", "•", "[1] 출처 12"].map(String::from).into();
    let run = |pages: &[&str]| {
        let pages: Vec<String> = pages.iter().map(|p| p.to_string()).collect();
        audit_stream(&own, 9, &added, &pages, true).changed
    };
    // 줄이 나뉘고 번호가 바뀌고 쪽 번호가 붙어도 같다. 쪽 번호처럼 끝나는 글도
    assert_eq!(
        run(&[
            "첫 문\n장이다[3]. 둘째다.\n가\n가 나 • 셋째 1\n1",
            "[1]출처 12\n2"
        ]),
        0
    );
    // 줄 끝에서 나뉜 낱말, 나뉜 번호
    assert_eq!(
        run(&["첫 문-\n장이다[3], [4]. 둘째다. 가 가 나 • 셋째 1 [1] 출처 12 1"]),
        0
    );
    for bad in [
        "첫 문장이다[3]. 둘쨰다. 가 가 나 • 셋째 1 [1] 출처 12 1",
        "첫 문장이다. 둘째다. 가 가 나 • 셋째 1 [1] 출처 12 1",
        "첫 문장이다[3]. 둘째다. 가 셋째 1 가 나 • [1] 출처 12 1",
        "첫 문장이다[3]. 둘째다. 가 가 나 • 셋째 1 덧붙임 [1] 출처 12 1",
        "첫 문-장이다[3]. 둘째다. 가 가 나 • 셋째 1 [1] 출처 12 1",
    ] {
        assert!(run(&[bad]) > 0, "{bad}");
    }
}

/// 어느 글꼴에도 없는 글자는 빈 네모가 된다. 숨기지 않고 저장을 막는다
#[test]
fn a_letter_no_font_has_is_reported() {
    let (v, _) = convert(
        "글자 \u{10fffd} 하나.",
        "제목",
        Format::Pdf,
        &PaperInfo::default(),
        &HashMap::new(),
        &[],
    )
    .unwrap();
    assert!(v.audit.changed > 0);
    assert!(v.audit.examples[0].contains("글꼴에 없어"));
}

#[test]
fn webp_becomes_png_for_word() {
    let mut b = blocks();
    b.get_mut(&2).unwrap().picture = Some(picture(image::ImageFormat::WebP));
    let (_, files) = convert(
        "[[블록 2]]",
        "제목",
        Format::Docx,
        &PaperInfo::default(),
        &b,
        &[],
    )
    .unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&files[0].1)).unwrap();
    assert!(z.by_name("word/media/image-1.png").is_ok());
    assert_eq!(
        convert(
            "[[블록 2]]",
            "제목",
            Format::Pdf,
            &PaperInfo::default(),
            &b,
            &[]
        )
        .unwrap()
        .0
        .audit
        .changed,
        0
    );
}

const PAPERS: [Format; 3] = [Format::Acm, Format::Ieee, Format::Kcc];

fn info() -> PaperInfo {
    let who = |name: &str, en: &str, org: &str, org_en: &str, mail: &str| paper::Author {
        name: name.into(),
        name_en: en.into(),
        org: org.into(),
        org_en: org_en.into(),
        email: mail.into(),
    };
    PaperInfo {
        title: String::new(),
        blind: false,
        title_en: "Shade \"and\" *Heat*".into(),
        authors: vec![
            who(
                "홍길동°",
                "Gildong Hong",
                "여백대학교",
                "Yeobaek University",
                "hong@a.example",
            ),
            who("김나무", "Namu Kim", "여백대학교", "Yeobaek University", ""),
            who("이그늘", "", "그늘연구소", "Shade Lab", "lee@b.example"),
            who("박넷째", "Net Park", "", "", ""),
        ],
        keywords: "shade,  urban heat ,, trees".into(),
    }
}

fn paper_body() -> String {
    format!(
        "# 초록\n\n그늘을 쟀다[1]. 둘째 줄.\n\n요약의 둘째 문단이다.\n\n{}\n\n# 감사의 글\n\n고맙다.",
        BODY.replace('🌳', "")
    )
}

#[test]
fn conference_formats_keep_every_sentence() {
    for f in PAPERS {
        for blind in [false, true] {
            let info = PaperInfo { blind, ..info() };
            let (v, files) =
                convert(&paper_body(), "제목 *하나*", f, &info, &blocks(), &[]).unwrap();
            let read = pdf_text(&files);
            assert_eq!(v.audit.changed, 0, "{f:?} {:?}\n{read}", v.audit.examples);
            let solid: String = read.split_whitespace().collect();
            for who in ["Gildong", "hong@a.example", "ShadeLab"] {
                assert_eq!(solid.contains(who), !blind, "{f:?} {blind} {who}");
            }
            // 파일의 정보 칸에도 저자가 없다
            let raw = String::from_utf8_lossy(&files[0].1);
            assert!(!raw.contains("/Author"));
            assert!(!solid.contains("초록"), "형식의 이름으로 바뀐다");
        }
    }
}

/// 긴 영문은 줄 끝에서 낱말이 나뉜다. 그래도 같은 문장으로 읽는다
#[test]
fn hyphenated_english_is_the_same_sentence() {
    let long = "Internationalization considerations notwithstanding, state-of-the-art characterization methodologies underrepresent heterogeneous microclimatic neighborhoods [1]. ".repeat(12);
    let body =
        format!("# Abstract\n\n{long}\n\n# Introduction\n\n{long}\n\n[1] A, https://a.example/1");
    for f in PAPERS {
        let (v, files) = convert(&body, "T", f, &info(), &HashMap::new(), &[]).unwrap();
        assert_eq!(
            v.audit.changed,
            0,
            "{f:?} {:?}\n{}",
            v.audit.examples,
            pdf_text(&files)
        );
    }
}

#[test]
fn section_numbers_follow_the_format_unless_written_by_hand() {
    let numbers = |text: &str, f: Format| -> Vec<(usize, String)> {
        let mut b = build(text, &HashMap::new(), &[], f);
        paper::number_headings(&mut b.out, f);
        b.out
            .iter()
            .filter_map(|o| match o {
                Out::Heading(l, n, _) => Some((*l, n.clone())),
                _ => None,
            })
            .collect()
    };
    let text = "# 가\n## 나\n## 다\n### 라\n# 마\n# 감사의 글";
    let of = |f| {
        numbers(text, f)
            .into_iter()
            .map(|x| x.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(of(Format::Ieee), ["I.", "A.", "B.", "1)", "II.", ""]);
    assert_eq!(of(Format::Kcc), ["1.", "1.1", "1.2", "1.2.1", "2.", ""]);
    assert_eq!(of(Format::Acm), ["1", "1.1", "1.2", "1.2.1", "2", ""]);
    assert!(
        numbers("# 1. 서론\n# 결론", Format::Kcc)
            .iter()
            .all(|x| x.1.is_empty())
    );
    assert_eq!(
        numbers("## 가\n### 나", Format::Kcc),
        [(1, "1.".into()), (2, "1.1".into())]
    );
}

#[test]
fn missing_parts_are_listed() {
    let (v, _) = convert(
        "홍길동이 썼다.",
        "제목",
        Format::Kcc,
        &PaperInfo::default(),
        &HashMap::new(),
        &[],
    )
    .unwrap();
    let all = v.blanks.join("\n");
    for t in [
        "요약이 없습니다",
        "저자가 비었습니다",
        "영문 제목",
        "참고문헌이 없습니다",
        "지금 1쪽",
    ] {
        assert!(all.contains(t), "{t}\n{all}");
    }
    let blind = PaperInfo {
        authors: vec![paper::Author {
            name: "홍길동".into(),
            ..Default::default()
        }],
        blind: true,
        ..Default::default()
    };
    let (v, _) = convert(
        "홍길동이 썼다.",
        "제목",
        Format::Kcc,
        &blind,
        &HashMap::new(),
        &[],
    )
    .unwrap();
    assert!(
        v.before
            .iter()
            .any(|b| b.contains("본문에 저자 정보가 있습니다: 홍길동"))
    );
    assert!(
        v.blanks
            .iter()
            .any(|b| b == "저자 1: 소속, 영문 이름, 영문 소속, 이메일")
    );
}

#[test]
fn author_info_is_kept_beside_the_doc() {
    let dir = std::env::temp_dir().join(format!("yeobaek-paper-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("본문.txt");
    std::fs::write(&path, "글.\n").unwrap();
    let (s, _) = Session::open(&path).unwrap();
    assert_eq!(s.paper_info().unwrap(), PaperInfo::default());
    s.save_paper_info(&info()).unwrap();
    assert_eq!(s.paper_info().unwrap(), info());
    assert!(dir.join(".yeobaek/본문.txt.paper.json").is_file());
    // 변환할 때 고친 제목은 다음에도 나온다. 글의 제목과 같거나 비우면 글의 제목을 따른다
    let own = s.default_title();
    assert_eq!(s.convert_start().unwrap().title, own);
    for (typed, kept, shown) in [
        ("고친 제목: 하나?", "고친 제목: 하나?", "고친 제목: 하나?"),
        (own.as_str(), "", own.as_str()),
        ("  ", "  ", own.as_str()),
    ] {
        let title = typed.to_string();
        s.save_paper_info(&PaperInfo { title, ..info() }).unwrap();
        let start = s.convert_start().unwrap();
        assert_eq!(
            (start.title.as_str(), start.paper.title.as_str()),
            (shown, kept)
        );
        assert_eq!(start.paper.authors, info().authors);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn random_markup_stays_literal_in_papers() {
    let texts: Vec<String> = messy(10, 25).iter().map(|t| t.replace('🌳', "")).collect();
    literal(texts, &PAPERS);
}

const EVERY: [Format; 7] = [
    Format::Html,
    Format::Markdown,
    Format::Pdf,
    Format::Docx,
    Format::Acm,
    Format::Ieee,
    Format::Kcc,
];

fn made(text: &str, f: Format) -> ConvertView {
    convert(text, "제목", f, &info(), &blocks(), &[]).unwrap().0
}

#[test]
fn no_source_is_dropped_or_pointed_elsewhere() {
    let two = "첫 주장[1]. 둘째 주장[2].\n\n[1] 위키백과, https://ko.wikipedia.org/wiki/한국\n[2] 위키백과, https://ko.wikipedia.org/wiki/일본";
    let page =
        "첫 주장[1]. 둘째 주장[2].\n\n[1] 가, 12쪽, https://a.kr/x\n[2] 나, 90쪽, https://a.kr/x";
    for t in [two, page] {
        for f in EVERY {
            assert_eq!(made(t, f).audit.changed, 0, "{f:?}");
        }
        let h = made(t, Format::Html).source;
        assert!(h.contains("둘째 주장[2]"));
        assert_eq!(h.matches("<li>").count(), 2, "{h}");
    }
    assert!(
        made(two, Format::Html)
            .source
            .contains("href=\"https://ko.wikipedia.org/wiki/일본\"")
    );
    // 써줘가 같은 줄을 두 목록에 넣은 것은 여전히 하나로
    let same = "가[1].\n\n[1] 에이, https://a.kr/1\n\n나[1].\n\n[1] 에이, https://a.kr/1";
    assert_eq!(made(same, Format::Html).source.matches("<li>").count(), 1);
}

#[test]
fn brackets_without_a_source_stay_as_written() {
    let raw = "사업 기간은 [2019-2023]이고 값은 [1,000]원, 요원 [007], 온도 [+5]도다.";
    let listed = format!("{raw} 근거다[2].\n\n[1] 에이, https://a.kr/1\n[2] 비, https://a.kr/2");
    for f in EVERY {
        for t in [raw, listed.as_str()] {
            assert_eq!(made(t, f).audit.changed, 0, "{f:?}");
        }
    }
    for f in [Format::Html, Format::Markdown] {
        let s = made(&listed, f).source.replace('\\', "");
        assert!(s.contains(raw), "{s}");
    }
    // 검사도 이런 대괄호를 봐주지 않는다
    let own = own_lines(&listed, &doc::parse(&listed));
    let bad = [own[0].text.replace("[2019-2023]", "[2019, 2020]")];
    assert_ne!(audit(&own, 2, &[], &bad).changed, 0);
}

#[test]
fn half_known_citations_do_not_change_meaning() {
    // 목록이 하나면 번호를 그대로 둔다
    let one = "가[2]. 나[1, 9].\n\n[1] 에이, https://a.kr/1\n[2] 비, https://a.kr/2";
    let v = made(one, Format::Html);
    assert_eq!(v.audit.changed, 0);
    assert!(v.source.contains("가[2]. 나[1, 9]."));
    assert!(v.source.find("에이").unwrap() < v.source.find("비,").unwrap());
    // 여럿이면 이을 수 없으니 잠그고 어디인지 알린다
    let many = format!("{one}\n\n다[1].\n\n[1] 씨, https://a.kr/3");
    for f in EVERY {
        let a = made(&many, f).audit;
        assert_eq!(a.changed, 1);
        assert!(a.examples[0].starts_with("[1, 9]"), "{:?}", a.examples);
    }
}

#[test]
fn ordinary_texts_are_not_blocked() {
    let hyphen = "different configurations surfaces fluctuate significantly; official first-floor state-of-the-art measurements. ".repeat(12);
    for (name, t) in [
        ("하이픈", hyphen.as_str()),
        (
            "이어 붙은 글자",
            "The office affirmed efficient flows, fjord ffl. ﬁne ﬂow",
        ),
        (
            "0으로 시작하는 번호",
            "가[01].\n\n[01] 에이, https://a.kr/1\n[02] 비, https://a.kr/2",
        ),
        (
            "캡션과 같은 줄",
            "[[블록 1]]\n\n표 1. 그늘과 햇볕의 기온\n\n27.1\n\n끝",
        ),
        ("홀로 있는 줄바꿈", "가나다.\r# 라마.\r\n바사."),
        ("풀어쓴 글자", "cafe\u{301} 나무"),
    ] {
        for f in EVERY {
            let a = made(t, f).audit;
            assert_eq!(a.changed, 0, "{name} {f:?} {:?}", a.examples);
        }
    }
    for t in ["# #", "## ##", "# #가#", "### \\#"] {
        assert_eq!(made(t, Format::Markdown).audit.changed, 0, "{t}");
    }
    for t in ["C #", "##", "a\\#"] {
        let (v, _) = convert("가", t, Format::Markdown, &info(), &blocks(), &[]).unwrap();
        assert_eq!(v.audit.changed, 0, "{t}");
    }
}

const CODE: &str = "글이다[1]. [안내 (둘째)](https://ko.wikipedia.org/wiki/나무_(식물)?a=1&b=2)를 보라.\n\n\
```python\ndef f(x):\n\tif x[1] < 2 && \"a\":  # [글](https://no.kr)\n\n        return '**x**'  \n# 제목 아님\n- 목록 아님\n[[블록 1]]\n```\n\
바로 이은 글. [같은 글](https://a.kr).\n\n[1] [책](https://b.kr/1), 12쪽\n[2] 나, https://b.kr/2";

#[test]
fn code_and_links_look_like_code_and_links() {
    for f in EVERY {
        let v = made(CODE, f);
        assert_eq!(
            v.audit.changed, 0,
            "{f:?} {:?}\n{}",
            v.audit.examples, v.source
        );
        assert!(
            v.changes.iter().any(|c| c.contains("코드 1개")),
            "{:?}",
            v.changes
        );
        assert!(
            v.changes.iter().any(|c| c.contains("링크 2개")),
            "{:?}",
            v.changes
        );
    }
    let v = made(CODE, Format::Html);
    let body = "def f(x):\n\tif x[1] < 2 && \"a\":  # [글](https://no.kr)\n\n        return '**x**'  \n# 제목 아님\n- 목록 아님\n[[블록 1]]";
    let code = format!(
        "<pre><code class=\"language-python\">{}\n</code></pre>",
        self::html::esc(body)
    );
    assert!(v.source.contains(&code), "{}", v.source);
    assert!(v.source.contains(
        "<a href=\"https://ko.wikipedia.org/wiki/나무_(식물)?a=1&amp;b=2\">안내 (둘째)</a>를"
    ));
    assert!(
        v.source
            .contains("<li><a href=\"https://b.kr/1\">책</a>, 12쪽</li>")
    );
    assert!(
        v.plain.contains(body),
        "글로 붙여도 코드의 빈칸이 남는다: {}",
        v.plain
    );
    let m = made(CODE, Format::Markdown).source;
    assert!(m.contains(&format!("```python\n{body}\n```")), "{m}");
    assert!(m.contains("[같은 글](https://a.kr)."), "{m}");
    // 울타리를 담은 코드는 더 길게 감싼다
    let m = made("````\n```\n가\n```\n````", Format::Markdown).source;
    assert!(m.contains("````\n```\n가\n```\n````"), "{m}");
}

const LOOKS: &str = "# **요점**\n\n이 **말[1]은 `x**2`와 [책](https://a.kr/1)**을 본다. **뜻(말)**은 **가** **나** 2**3 *하나*.\n\n\
> **첫** 줄이다[1].\n> 둘째 `줄`\n>\n> 1. 셋째\n이어 쓴 글.\n\n- **목록**: 글\n\n[1] **가** `나`, https://b.kr/1\n[2] 다, https://b.kr/2";

#[test]
fn bold_code_and_quotes_get_their_look() {
    for f in EVERY {
        let v = made(LOOKS, f);
        assert_eq!(
            v.audit.changed, 0,
            "{f:?} {:?}\n{}",
            v.audit.examples, v.source
        );
        for say in ["인용문 1개", "7곳을 굵게", "2곳을 코드 글씨로"] {
            let any = v.changes.iter().any(|c| c.contains(say));
            assert!(any, "{say} {:?}", v.changes);
        }
    }
    let line = "이 <strong>말[1]은 <code>x**2</code>와 <a href=\"https://a.kr/1\">책</a></strong>을 본다. <strong>뜻(말)</strong>은 <strong>가</strong> <strong>나</strong> 2**3 *하나*.";
    let quote = "<blockquote>\n<p><strong>첫</strong> 줄이다[1].<br>\n둘째 <code>줄</code></p>\n<p>1. 셋째</p>\n</blockquote>\n<p>이어 쓴 글.</p>";
    let v = made(LOOKS, Format::Html);
    assert!(v.source.contains(line), "{}", v.source);
    assert!(v.source.contains(quote), "{}", v.source);
    // 마크다운을 푼 것도 같다: 닫는 `**`가 부호 뒤, 글자 앞이어도 굵게로 읽힌다
    let v = made(LOOKS, Format::Markdown);
    let shown = v.preview.replace("<br />", "<br>");
    assert!(shown.contains(line), "{shown}\n{}", v.source);
    assert!(shown.contains(quote), "{shown}\n{}", v.source);
    assert!(v.source.contains("## **요점**"), "{}", v.source);
    assert!(
        v.source.contains("<strong>뜻(말)</strong>은"),
        "{}",
        v.source
    );
    let (_, files) = convert(LOOKS, "제목", Format::Docx, &info(), &blocks(), &[]).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&files[0].1)).unwrap();
    let mut doc = String::new();
    let mut f = zip.by_name("word/document.xml").unwrap();
    std::io::Read::read_to_string(&mut f, &mut doc).unwrap();
    for part in [
        "<w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">뜻(말)</w:t>",
        "<w:rStyle w:val=\"InlineCode\"/><w:b/></w:rPr><w:t xml:space=\"preserve\">x**2</w:t>",
        "<w:rStyle w:val=\"Hyperlink\"/><w:b/></w:rPr>",
        "<w:pStyle w:val=\"QuoteText\"/>",
        "<w:r><w:t xml:space=\"preserve\">은 </w:t>",
    ] {
        assert!(doc.contains(part), "{part}\n{doc}");
    }
}

/// 줄끼리 견주어서는 안 보이는 것도 잡는가
#[test]
fn lost_addresses_and_spaces_in_code_are_caught() {
    let good = made(CODE, Format::Html).source;
    let run = |h: &str| {
        let mut a = Audit::default();
        audit::Marks::of(CODE).check_html(h, &mut a);
        a.changed
    };
    assert_eq!(run(&good), 0);
    for (from, to) in [
        ("href=\"https://a.kr\"", "href=\"https://b.kr\""),
        ("\tif", " if"),
        ("**x**", "**y**"),
        ("no.kr)\n\n", "no.kr)\n"),
        ("        return", "    return"),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good, "{from}");
        assert_eq!(run(&bad), 1, "{from}");
    }
}

/// 긴 코드 줄은 단 밖으로 나가지 않는다
#[test]
fn long_code_stays_inside_the_column() {
    let long = format!(
        "```\n{}\n    {}\n{}\n```",
        "x".repeat(300),
        "ab cd ".repeat(40),
        "가나".repeat(80)
    );
    for f in [Format::Pdf, Format::Acm, Format::Ieee, Format::Kcc] {
        assert_eq!(made(&long, f).audit.changed, 0, "{f:?}");
    }
}

#[test]
fn a_failed_check_is_quick() {
    let own = own_lines(&("\u{200b}\n항목\n글.\n".repeat(60) + "없는 글"), &[]);
    let added = vec!["•".to_string(); 60];
    let page = ["• 항목 글. ".repeat(60)];
    let t = std::time::Instant::now();
    assert_ne!(audit_stream(&own, 0, &added, &page, false).changed, 0);
    assert!(t.elapsed().as_secs() < 5);
}

#[test]
fn numbers_that_start_a_heading() {
    let h = |t: &str| {
        made(t, Format::Acm)
            .changes
            .iter()
            .any(|c| c.contains("앞에 번호를"))
    };
    assert!(h("# 3 가지 이유\n\n가\n\n# 결론\n\n나"));
    assert!(!h("# 1 서론\n\n가\n\n# 2 결론\n\n나"));
    assert!(!h("# 1. 서론\n\n가\n\n# 결론\n\n나"));
}

#[test]
fn blind_check_finds_marked_names_and_places() {
    let who = PaperInfo {
        blind: true,
        authors: vec![paper::Author {
            name: "홍길동°".into(),
            org: "여백대학교".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let (v, _) = convert(
        "홍길동은 여백대학교에서 쟀다.",
        "제목",
        Format::Kcc,
        &who,
        &blocks(),
        &[],
    )
    .unwrap();
    for w in ["홍길동", "여백대학교"] {
        assert!(
            v.before.iter().any(|b| b.ends_with(&format!(": {w}"))),
            "{:?}",
            v.before
        );
    }
}

/// 앱이 넣은 글의 번호는 함께 넣은 목록으로, 손으로 쓴 글의 번호는 손으로 단 목록으로 잇는다
#[test]
fn numbers_follow_the_list_that_came_with_the_text() {
    // 줄과, 그 줄을 넣은 요청(0이면 손으로 썼다)
    let read = |lines: &[(&str, i64)]| {
        let text: Vec<&str> = lines.iter().map(|l| l.0).collect();
        let made: Vec<_> = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.1 != 0)
            .map(|(i, l)| (i, l.1, l.0.chars().count()))
            .collect();
        convert(
            &text.join("\n"),
            "제목",
            Format::Markdown,
            &PaperInfo::default(),
            &HashMap::new(),
            &made,
        )
        .unwrap()
        .0
        .source
    };
    let (shade, price) = ("[1] 숲, https://a.example/1", "[1] 값, https://b.example/1");
    let list = |s: &str| s.split_once("## 참고 자료\n\n").unwrap().1.to_string();
    // 둘째 글이 첫 글과 그 목록 사이에 끼었다
    let s = read(&[
        ("그늘은 시원하다[1].", 5),
        ("", 0),
        ("나무는 비싸다[1].", 6),
        ("", 0),
        (price, 6),
        ("", 0),
        (shade, 5),
    ]);
    assert!(
        s.contains("시원하다\\[1\\]") && s.contains("비싸다\\[2\\]"),
        "{s}"
    );
    let want = "1. 숲, <https://a.example/1>\n2. 값, <https://b.example/1>";
    assert_eq!(list(&s).trim(), want);
    // 내 글과 내 참고 문헌 사이에 앱이 넣은 글이 있다
    let (one, two) = ("[1] 홍길동, 책 하나", "[2] 김철수, 책 둘");
    let s = read(&[
        ("내 주장이다[1].", 0),
        ("", 0),
        ("그늘은 시원하다[1].", 5),
        ("", 0),
        (shade, 5),
        ("", 0),
        ("둘째 주장이다[2].", 0),
        ("", 0),
        (one, 0),
        (two, 0),
    ]);
    assert!(
        s.contains("내 주장이다\\[1\\]") && s.contains("시원하다\\[2\\]"),
        "{s}"
    );
    let want = "1. 홍길동, 책 하나\n2. 숲, <https://a.example/1>\n3. 김철수, 책 둘";
    assert_eq!(list(&s).trim(), want);
    // 앱이 넣은 글을 지우고 내 말로 다시 썼다. 바로 아래의 목록이다
    let s = read(&[
        ("내 말로 다시 썼다[1].", 0),
        ("", 0),
        (shade, 5),
        ("", 0),
        ("내 주장이다[1][2].", 0),
        ("", 0),
        (one, 0),
        (two, 0),
    ]);
    assert!(
        s.contains("다시 썼다\\[1\\]") && s.contains("주장이다\\[2\\]\\[3\\]"),
        "{s}"
    );
    let want = "1. 숲, <https://a.example/1>\n2. 홍길동, 책 하나\n3. 김철수, 책 둘";
    assert_eq!(list(&s).trim(), want);
}

/// 손으로 쓴 글의 번호를 앱이 넣은 글의 목록으로 이었으면 그 문장을 짚어 알린다
#[test]
fn a_guessed_source_is_named_before_export() {
    let before = |text: &str, made: &[(usize, i64, usize)]| {
        convert(
            text,
            "제목",
            Format::Markdown,
            &PaperInfo::default(),
            &HashMap::new(),
            made,
        )
        .unwrap()
        .0
        .before
    };
    let own = "내 주장이다[1].\n\n그늘은 시원하다[1].\n\n[1] 숲, https://a.example/1";
    let made = [(2, 5, 10), (4, 5, 25)];
    let said = before(own, &made);
    let guess: Vec<_> = said
        .iter()
        .filter(|b| b.contains("맞는지 보세요: "))
        .collect();
    assert_eq!(guess.len(), 1, "{said:?}");
    assert!(guess[0].contains("숲") && guess[0].contains("내 주장이다"));
    // 내 목록이 있으면 짐작이 아니다
    let listed = format!("{own}\n\n참고 문헌\n\n[1] 홍길동");
    let said = before(&listed, &made);
    assert!(
        !said.iter().any(|b| b.contains("추천 글의 출처")),
        "{said:?}"
    );
}
