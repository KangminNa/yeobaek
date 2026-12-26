//! 바이트를 글자로 푼다. 공공데이터 CSV와 옛 윈도우 메모장 글은 UTF-8이 아니라 CP949(EUC-KR을 넓힌 것)다.
//! 짐작이 틀리면 멀쩡해 보이는 엉뚱한 글자가 나오므로, 미심쩍으면 풀지 않고 실패로 알린다.

use std::io;
use std::path::Path;

use encoding_rs::{EUC_KR, Encoding};

const UNKNOWN: &str = "글자를 알아볼 수 없습니다. UTF-8로 저장해 다시 넣어 주세요";

/// 하나도 잃지 않고 풀린 글만 준다. 순서: UTF-8, 앞의 표시(BOM)가 말하는 것, 옛 한글 인코딩
pub fn decode(bytes: &[u8]) -> Option<String> {
    if let Some((encoding, mark)) = Encoding::for_bom(bytes) {
        return encoding
            .decode_without_bom_handling_and_without_replacement(&bytes[mark..])
            .map(|t| t.into_owned());
    }
    if let Ok(t) = std::str::from_utf8(bytes) {
        return Some(t.into());
    }
    // 몇 글자만 깨진 UTF-8도 CP949로 풀리는 일이 있다("조사" → "議곗궗"). 0은 표시 없는 UTF-16이나 글이 아닌 파일이다
    if damaged_utf8(bytes).is_some() || bytes.contains(&0) {
        return None;
    }
    let t = EUC_KR.decode_without_bom_handling_and_without_replacement(bytes)?;
    // 다른 나라의 옛 인코딩도 오류 없이 풀릴 수 있다. 한글보다 한자가 많으면 한국어 글로 보지 않는다
    let count = |a: char, z: char| t.chars().filter(|c| (a..=z).contains(c)).count();
    let hanja = count('\u{4e00}', '\u{9fff}') + count('\u{f900}', '\u{faff}');
    (count('가', '힣') >= hanja).then(|| t.into_owned())
}

/// 자료의 글자. 몇 글자만 깨진 UTF-8이면 그 글자만 �로 바꿔 읽는다(찾기에는 나머지가 쓸모 있다)
pub(crate) fn material(bytes: &[u8]) -> Result<String, String> {
    decode(bytes)
        .or_else(|| damaged_utf8(bytes))
        .ok_or_else(|| UNKNOWN.into())
}

/// 글 파일을 읽는다. 고쳐 쓸 글이므로 한 글자라도 잃을 것 같으면 `InvalidData`다.
/// UTF-8이면 앞의 표시까지 그대로 둔다
pub fn read_text(path: &Path) -> io::Result<String> {
    text(std::fs::read(path)?)
}

/// 읽어 둔 글 파일의 글자([`read_text`])
pub fn text(bytes: Vec<u8>) -> io::Result<String> {
    String::from_utf8(bytes).or_else(|e| {
        decode(e.as_bytes()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, UNKNOWN))
    })
}

/// UTF-8인데 드문드문 깨진 글이면 깨진 곳을 �로 바꾼 글. CP949 글은 UTF-8로 거의 풀리지 않는다
fn damaged_utf8(bytes: &[u8]) -> Option<String> {
    let t = String::from_utf8_lossy(bytes);
    let broken = t.chars().filter(|c| *c == '\u{fffd}').count();
    // 두 바이트 글자는 CP949 글에서도 우연히 나온다. 세 바이트부터 센다
    let good = t.chars().filter(|c| c.len_utf8() >= 3).count() - broken;
    (broken > 0 && good >= broken * 5).then(|| t.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cp949(s: &str) -> Vec<u8> {
        let (b, _, bad) = EUC_KR.encode(s);
        assert!(!bad);
        b.into_owned()
    }

    #[test]
    fn old_korean_and_utf16_text_is_read() {
        // 똠, 펲은 EUC-KR에는 없고 CP949에만 있다
        for s in [
            "시도,인구\r\n서울,9386034\r\n",
            "똠방각하 펲시콜라",
            "면적(㎡),1",
            "大韓民國은 민주공화국이다",
        ] {
            assert_eq!(decode(&cp949(s)).as_deref(), Some(s));
            assert_eq!(decode(s.as_bytes()).as_deref(), Some(s));
        }
        let mut le = vec![0xff, 0xfe];
        le.extend("서울\t1".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode(&le).as_deref(), Some("서울\t1"));
        assert_eq!(decode("\u{feff}서울".as_bytes()).as_deref(), Some("서울"));
    }

    #[test]
    fn a_wrong_guess_is_refused() {
        // 한 바이트가 빠진 UTF-8: CP949로 풀면 엉뚱한 글자가 된다. 자료로는 읽고, 고쳐 쓸 글로는 읽지 않는다
        let mut cut = "조사 조사 조사 글".as_bytes().to_vec();
        cut.pop();
        assert!(
            EUC_KR
                .decode_without_bom_handling_and_without_replacement(&cut)
                .is_some()
        );
        assert_eq!(decode(&cut), None);
        assert!(material(&cut).unwrap().starts_with("조사 조사 조사 "));
        assert!(text(cut).is_err());
        // 라틴 글자, 중국어(GBK), 표시 없는 UTF-16, 글이 아닌 것
        let gbk = encoding_rs::GBK.encode("中国文学").0;
        let utf16: Vec<u8> = "자료 사람"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for b in [&b"caf\xe9 au lait"[..], &gbk, &utf16, &[0xff, 0xfe, 0x00]] {
            assert_eq!(decode(b), None, "{b:?}");
            assert!(material(b).is_err());
        }
    }
}
