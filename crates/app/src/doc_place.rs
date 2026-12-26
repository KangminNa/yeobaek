//! 글을 열기 전에 자리를 본다: 여백은 글 옆 `.yeobaek/`에 지운 문장과 입력 시각을 남기므로,
//! 동기화 폴더에서 열면 그것이 클라우드로 올라가고 네트워크 드라이브에서는 기록 파일이 깨질 수 있다.
//! 그런 글은 그 자리에서 열지 않고, 서재에 사본을 만들어 열지 묻는다. 원래 파일은 읽기만 한다.

use std::path::{Path, PathBuf};

use yeobaek_library::root::{self, Probe};
use yeobaek_library::{Library, decode};

use crate::convert::title_of;
use crate::session::{db_path, io_why, purpose_path, write_atomically};

/// 이 글을 어디서 여나
#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    /// 그 자리에서
    Here,
    /// 서재의 사본에서. 사용자에게 물을 말
    Copy(String),
}

/// 글의 자리를 본다. 사본을 둘 곳도 없으면 무엇을 할지 돌려준다
pub fn place(file: &Path, library: Option<&Library>, probe: &dyn Probe) -> Result<Place, String> {
    let Err(at) = root::check_doc(file, probe) else {
        return Ok(Place::Here);
    };
    let library = library.ok_or_else(|| format!("{at}의 글입니다. 서재를 먼저 골라 주세요"))?;
    if let Err(at) = root::check_doc(&library.root().join("글"), probe) {
        return Err(format!(
            "서재가 {at}에 있습니다. 설정에서 다른 폴더를 서재로 고르고, 글 폴더를 그리로 옮겨 주세요"
        ));
    }
    let mut ask = format!(
        "이 글은 {at}에 있습니다. 여백은 지운 문장과 입력 시각을 글 옆에 기록하므로, 여기서 열면 그 기록이 이 컴퓨터 밖으로 나갑니다.\n\n\
         서재에 사본을 만들어 열까요? 원래 파일은 그대로 두고, 앞으로 쓰는 글은 사본에만 저장합니다."
    );
    let title = title_for(file);
    if library.root().join("글").join(&title).exists() {
        ask.push_str(&format!(
            "\n\n서재에 \u{201c}{title}\u{201d}이(가) 이미 있습니다. 전에 만든 사본이라면 취소하고 그 글을 여세요."
        ));
    }
    if db_path(file)?.exists() {
        ask.push_str(
            "\n\n전에 여백에서 연 글이라 기록(.yeobaek 폴더)이 옆에 있습니다. 모은 자료와 대화는 사본에 따라오지 않습니다. \
             함께 옮기려면 취소하고, 여백을 끈 뒤 글과 .yeobaek 폴더를 서재의 글 폴더 안 새 폴더로 옮겨 여세요.",
        );
    }
    Ok(Place::Copy(ask))
}

/// 서재에 사본(`글/<제목>/본문.txt`)을 만든다. 같은 제목이 있으면 뒤에 번호를 붙인다. 옆의 `목적.txt`도 가져온다
pub fn copy(file: &Path, library: &Library) -> Result<PathBuf, String> {
    let read = |p: &Path| decode::read_text(p).map_err(|e| io_why(&e));
    let text = read(file)?; // 읽지 못하면 빈 글 폴더를 남기지 않게 먼저 읽는다
    let title = title_for(file);
    let free = (1..1000)
        .map(|n| match n {
            1 => title.clone(),
            n => format!("{title} {n}"),
        })
        .find(|t| !library.root().join("글").join(t).exists())
        .ok_or("같은 제목의 글이 너무 많습니다")?;
    let to = library.new_doc(&free)?;
    write_atomically(&to, &text)?;
    if let Ok(purpose) = read(&purpose_path(file)) {
        write_atomically(&purpose_path(&to), &purpose)?;
    }
    Ok(to)
}

/// 서재에서 쓸 수 있는 제목으로
fn title_for(file: &Path) -> String {
    let t: String = title_of(file)
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(70)
        .collect();
    match t.trim().trim_start_matches('.').trim() {
        "" => "가져온 글".into(),
        t => t.into(),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;
    use crate::session::tests::temp_dir;

    /// `cloud` 아래만 iCloud인 홈. 나머지는 진짜 파일 시스템
    struct Home(PathBuf);
    impl Probe for Home {
        fn home(&self) -> Option<PathBuf> {
            Some(self.0.clone())
        }
        fn exists(&self, p: &Path) -> bool {
            p.exists()
        }
        fn is_file(&self, p: &Path) -> bool {
            p.is_file()
        }
        fn names(&self, _: &Path) -> Vec<OsString> {
            Vec::new()
        }
        fn network_fs(&self, _: &Path) -> Option<String> {
            None
        }
        fn env(&self, _: &str) -> Option<PathBuf> {
            None
        }
    }

    #[test]
    fn a_synced_doc_opens_as_a_copy_and_leaves_nothing_beside_the_original() {
        let home = temp_dir("doc-place").canonicalize().unwrap();
        let cloud = home.join("Library/Mobile Documents/com~apple~CloudDocs");
        std::fs::create_dir_all(cloud.join("나무: 이야기")).unwrap();
        let file = cloud.join("나무: 이야기/본문.txt");
        std::fs::write(&file, "첫 문장.\r\n").unwrap();
        std::fs::write(purpose_path(&file), "목적").unwrap();
        let probe = Home(home.clone());
        assert!(place(&file, None, &probe).unwrap_err().contains("서재를"));

        let lib = Library::init(home.join("여백")).unwrap();
        let Ok(Place::Copy(ask)) = place(&file, Some(&lib), &probe) else {
            panic!("묻지 않았다")
        };
        assert!(ask.contains("iCloud Drive") && ask.contains("원래 파일은 그대로"));
        assert!(!ask.contains("이미 있습니다") && !ask.contains("따라오지"));

        let to = copy(&file, &lib).unwrap();
        assert_eq!(to, home.join("여백/글/나무  이야기/본문.txt"));
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "첫 문장.\r\n");
        assert_eq!(std::fs::read_to_string(purpose_path(&to)).unwrap(), "목적");
        assert_eq!(place(&to, Some(&lib), &probe), Ok(Place::Here));
        let beside = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(beside, 2, "원래 폴더에 아무것도 만들지 않는다");

        // 다시 열면 전에 만든 사본이 있다고 말하고, 그래도 만들면 덮지 않는다
        std::fs::create_dir(file.with_file_name(".yeobaek")).unwrap();
        std::fs::write(db_path(&file).unwrap(), "").unwrap();
        let Ok(Place::Copy(ask)) = place(&file, Some(&lib), &probe) else {
            panic!("묻지 않았다")
        };
        assert!(
            ask.contains("이미 있습니다") && ask.contains("따라오지"),
            "{ask}"
        );
        let again = copy(&file, &lib).unwrap();
        assert!(again.ends_with("나무  이야기 2/본문.txt"), "{again:?}");

        // 읽지 못하면 빈 글을 남기지 않는다
        let bad = cloud.join("깨짐.txt");
        std::fs::write(&bad, [0xff, 0x41]).unwrap();
        assert!(copy(&bad, &lib).unwrap_err().contains("UTF-8"));
        assert!(!home.join("여백/글/깨짐").exists());

        // 서재가 동기화 폴더에 있으면(나중에 iCloud를 켬) 서재를 바꾸라고 한다
        let lib = Library::init(cloud.join("여백")).unwrap();
        let e = place(&file, Some(&lib), &probe).unwrap_err();
        assert!(e.starts_with("서재가 iCloud Drive"), "{e}");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn titles_fit_the_library() {
        for (from, to) in [
            ("/가/초고.md", "초고"),
            ("/가/..숨김.txt", "숨김"),
            ("/본문.txt", "가져온 글"),
        ] {
            assert_eq!(title_for(Path::new(from)), to, "{from}");
        }
        let long = format!("/가/{}.txt", "글".repeat(200));
        assert_eq!(title_for(Path::new(&long)).chars().count(), 70);
    }
}
