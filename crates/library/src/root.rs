//! 서재 뿌리 고르기. 로컬 디스크의 폴더만 받는다.
//!
//! 거부하는 것(기획서 "서재는 내 컴퓨터에 있다"):
//! - 동기화 폴더: iCloud Drive(`~/Library/Mobile Documents`), `~/Library/CloudStorage`(Dropbox, Google Drive, OneDrive, Box),
//!   iCloud "데스크탑 및 문서"가 켜진 맥의 데스크탑·문서 폴더, 홈 바로 아래 Dropbox·Google Drive·OneDrive 같은 폴더,
//!   Windows의 OneDrive(환경 변수), 동기화 도구가 남기는 표시 파일(`.dropbox`, Syncthing `.stfolder`, Nextcloud·ownCloud 기록)이
//!   있는 폴더와 그 아래.
//! - 네트워크 드라이브: NFS, SMB(CIFS), SSHFS 등(Linux는 마운트 표, macOS는 "로컬 아님" 표시), Windows UNC 경로(`\\서버\...`).
//! - 홈 폴더 자체와 파일 시스템 뿌리(그 안에 `글/`, `자료/`, `세션/`을 만들게 된다).
//!
//! 판단은 [`Probe`](파일 시스템을 보는 창)로 하므로 시험에서 가짜 홈과 가짜 마운트를 쓸 수 있다.

use std::ffi::OsString;
use std::fmt;
use std::path::{Component, Path, PathBuf};

/// 서재로 쓸 수 없는 까닭. 사용자에게 그대로 보여준다
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// 동기화 폴더(무엇인지)
    Synced(String),
    /// 네트워크 드라이브(파일 시스템 종류)
    Network(String),
    /// 홈 폴더나 뿌리 자체
    TooBroad,
    /// 파일이다
    NotFolder,
    /// 상대 경로 등
    Invalid(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Synced(what) => write!(
                f,
                "{what} 동기화 폴더라 서재로 쓸 수 없습니다. 동기화 도구가 쓰는 중인 기록 파일을 옮기면 깨지고, 쓰는 행동 기록이 클라우드로 나갑니다. 동기화되지 않는 폴더를 골라 주세요"
            ),
            Refusal::Network(fs) => write!(
                f,
                "네트워크 드라이브({fs})라 서재로 쓸 수 없습니다. 기록 파일 잠금이 제대로 되지 않을 수 있습니다. 이 컴퓨터의 디스크에 있는 폴더를 골라 주세요"
            ),
            Refusal::TooBroad => write!(
                f,
                "홈 폴더나 디스크 맨 위는 서재로 쓸 수 없습니다. 그 안에 서재 폴더를 하나 만들어 골라 주세요(예: 여백)"
            ),
            Refusal::NotFolder => write!(f, "폴더가 아니라 파일입니다"),
            Refusal::Invalid(why) => write!(f, "{why}"),
        }
    }
}

/// 파일 시스템을 보는 창
pub trait Probe {
    fn home(&self) -> Option<PathBuf>;
    fn exists(&self, p: &Path) -> bool;
    fn is_file(&self, p: &Path) -> bool;
    /// 폴더 안 이름들(표시 파일 찾기). 읽지 못하면 빈 목록
    fn names(&self, dir: &Path) -> Vec<OsString>;
    /// 이 경로가 네트워크 파일 시스템이면 그 종류
    fn network_fs(&self, p: &Path) -> Option<String>;
    fn env(&self, key: &str) -> Option<PathBuf>;
}

/// 홈 바로 아래 동기화 폴더 이름(앞부분이 같으면 거부. "OneDrive - 회사" 같은 이름도 잡는다)
const HOME_SYNC: [(&str, &str); 10] = [
    ("Dropbox", "Dropbox"),
    ("Google Drive", "Google Drive"),
    ("GoogleDrive", "Google Drive"),
    ("OneDrive", "OneDrive"),
    ("iCloudDrive", "iCloud Drive"),
    ("Box", "Box"),
    ("pCloud Drive", "pCloud"),
    ("MEGA", "MEGA"),
    ("Nextcloud", "Nextcloud"),
    ("Yandex.Disk", "Yandex Disk"),
];

/// 폴더에 이 이름이 있으면 그 폴더와 아래는 동기화된다
const MARKERS: [(&str, &str); 6] = [
    (".dropbox", "Dropbox"),
    (".dropbox.cache", "Dropbox"),
    (".stfolder", "Syncthing"),
    (".owncloudsync.log", "ownCloud"),
    (".nextcloudsync.log", "Nextcloud"),
    (".tresorit", "Tresorit"),
];

/// 서재로 쓸 수 있는 폴더인지 본다. 아직 없는 폴더(기본 `~/여백`)도 받는다: 있는 가장 가까운 위 폴더로 판단한다
pub fn check(path: &Path, probe: &dyn Probe) -> Result<PathBuf, Refusal> {
    let raw = path.as_os_str().to_string_lossy();
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        return Err(Refusal::Network("공유 폴더 경로".into()));
    }
    if !path.is_absolute() {
        return Err(Refusal::Invalid("전체 경로로 골라 주세요".into()));
    }
    let path = normalize(path);
    if probe.is_file(&path) {
        return Err(Refusal::NotFolder);
    }
    if path.parent().is_none() {
        return Err(Refusal::TooBroad);
    }
    let home = probe.home().map(|h| normalize(&h));
    if home.as_deref() == Some(path.as_path()) {
        return Err(Refusal::TooBroad);
    }

    if let Some(home) = &home {
        synced_under_home(&path, home, probe)?;
    }
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(d) = probe.env(var)
            && !d.as_os_str().is_empty()
            && path.starts_with(normalize(&d))
        {
            return Err(Refusal::Synced("OneDrive".into()));
        }
    }
    // 자기 자신과 위 폴더들의 표시 파일
    for dir in path.ancestors().filter(|d| probe.exists(d)) {
        let names = probe.names(dir);
        for (marker, what) in MARKERS {
            if names.iter().any(|n| n == marker) {
                return Err(Refusal::Synced(what.into()));
            }
        }
        // Nextcloud·ownCloud 동기화 기록: .sync_XXXX.db, ._sync_XXXX.db
        if names.iter().any(|n| {
            let n = n.to_string_lossy();
            (n.starts_with(".sync_") || n.starts_with("._sync_")) && n.ends_with(".db")
        }) {
            return Err(Refusal::Synced("Nextcloud·ownCloud".into()));
        }
    }
    let existing = path
        .ancestors()
        .find(|d| probe.exists(d))
        .unwrap_or(Path::new("/"));
    if let Some(fs) = probe.network_fs(existing) {
        return Err(Refusal::Network(fs));
    }
    Ok(path)
}

/// 이 글 옆에 기록을 둬도 되나. 안 되면 어떤 곳인지("iCloud Drive 동기화 폴더").
/// 서재가 아니어도 되므로 홈 바로 아래의 글은 그대로 둔다. 글이나 폴더가 다른 곳을 가리키는 링크면 가리킨 곳도 본다
pub fn check_doc(file: &Path, probe: &dyn Probe) -> Result<(), String> {
    let file = std::path::absolute(file).map_err(|e| e.to_string())?;
    let mut at = vec![file.clone()];
    // Windows의 canonicalize는 `\\?\C:\...`를 돌려줘 공유 폴더로 잘못 본다
    if cfg!(unix)
        && let Ok(real) = file.canonicalize()
    {
        at.push(real);
    }
    for folder in at.iter().filter_map(|f| f.parent()) {
        match check(folder, probe) {
            Err(Refusal::Synced(what)) => return Err(format!("{what} 동기화 폴더")),
            Err(Refusal::Network(fs)) => return Err(format!("네트워크 드라이브({fs})")),
            _ => {}
        }
    }
    Ok(())
}

fn synced_under_home(path: &Path, home: &Path, probe: &dyn Probe) -> Result<(), Refusal> {
    let Ok(rel) = path.strip_prefix(home) else {
        return Ok(());
    };
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let first = parts.first().map(String::as_str).unwrap_or("");
    let second = parts.get(1).map(String::as_str).unwrap_or("");
    if first == "Library" && second == "Mobile Documents" {
        return Err(Refusal::Synced("iCloud Drive".into()));
    }
    if first == "Library" && second == "CloudStorage" {
        let what = parts
            .get(2)
            .map(|p| p.split('-').next().unwrap_or(p).to_string())
            .unwrap_or_else(|| "클라우드".into());
        return Err(Refusal::Synced(what));
    }
    // iCloud "데스크탑 및 문서 폴더"가 켜져 있으면 iCloud Drive 안에 Desktop이 생긴다
    if (first == "Desktop" || first == "Documents")
        && probe.exists(&home.join("Library/Mobile Documents/com~apple~CloudDocs/Desktop"))
    {
        return Err(Refusal::Synced("iCloud(데스크탑 및 문서)".into()));
    }
    for (prefix, what) in HOME_SYNC {
        if first == prefix || first.starts_with(&format!("{prefix} ")) {
            return Err(Refusal::Synced(what.into()));
        }
    }
    Ok(())
}

/// `.`과 `..`을 글자로만 푼다(아직 없는 폴더도 다뤄야 해서 canonicalize를 쓰지 않는다)
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 이 컴퓨터
pub struct RealProbe;

/// Linux 마운트 표에서 네트워크로 보는 파일 시스템
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
const NETWORK_FS: [&str; 16] = [
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "smbfs",
    "sshfs",
    "fuse.sshfs",
    "afs",
    "ceph",
    "glusterfs",
    "fuse.glusterfs",
    "fuse.rclone",
    "davfs",
    "fuse.davfs2",
    "fuse.s3fs",
    "fuse.gcsfuse",
];

impl Probe for RealProbe {
    fn home(&self) -> Option<PathBuf> {
        dirs::home_dir()
    }
    fn exists(&self, p: &Path) -> bool {
        p.exists()
    }
    fn is_file(&self, p: &Path) -> bool {
        p.is_file()
    }
    fn names(&self, dir: &Path) -> Vec<OsString> {
        std::fs::read_dir(dir)
            .map(|it| it.filter_map(|e| e.ok().map(|e| e.file_name())).collect())
            .unwrap_or_default()
    }
    fn network_fs(&self, p: &Path) -> Option<String> {
        network_fs(p)
    }
    fn env(&self, key: &str) -> Option<PathBuf> {
        std::env::var_os(key).map(PathBuf::from)
    }
}

#[cfg(target_os = "linux")]
fn network_fs(p: &Path) -> Option<String> {
    let table = std::fs::read_to_string("/proc/self/mounts").ok()?;
    let p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    mount_fs(&table, &p).filter(|fs| NETWORK_FS.contains(&fs.as_str()))
}

/// 마운트 표에서 이 경로를 담는 가장 긴 마운트 지점의 파일 시스템
pub fn mount_fs(table: &str, p: &Path) -> Option<String> {
    table
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let _dev = f.next()?;
            // 공백은 \040으로 적혀 있다
            let at = f.next()?.replace("\\040", " ");
            let fs = f.next()?;
            Some((PathBuf::from(at), fs.to_string()))
        })
        .filter(|(at, _)| p.starts_with(at))
        .max_by_key(|(at, _)| at.components().count())
        .map(|(_, fs)| fs)
}

#[cfg(target_os = "macos")]
fn network_fs(p: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c는 NUL로 끝나는 경로, st는 statfs가 채울 자리
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    if st.f_flags & libc::MNT_LOCAL as u32 != 0 {
        return None;
    }
    let name: Vec<u8> = st
        .f_fstypename
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as u8)
        .collect();
    Some(String::from_utf8_lossy(&name).into_owned())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn network_fs(_p: &Path) -> Option<String> {
    // Windows의 연결된 네트워크 드라이브(Z: 등)는 아직 알아보지 못한다. UNC 경로는 check에서 거부한다
    None
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;

    /// 윈도에서는 드라이브가 있어야 전체 경로다
    fn full(p: &str) -> PathBuf {
        if cfg!(windows) && p.starts_with('/') {
            format!("C:{p}").into()
        } else {
            p.into()
        }
    }

    #[derive(Default)]
    struct Fake {
        dirs: HashSet<PathBuf>,
        files: HashSet<PathBuf>,
        mounts: Vec<(PathBuf, String)>,
        env: HashMap<String, PathBuf>,
    }

    impl Fake {
        fn new() -> Self {
            let mut f = Self::default();
            for d in [
                "/",
                "/Users",
                "/Users/me",
                "/Users/me/Library",
                "/Users/me/Desktop",
            ] {
                f.dirs.insert(full(d));
            }
            f
        }
        fn dir(mut self, d: &str) -> Self {
            let p = full(d);
            for a in p.ancestors() {
                self.dirs.insert(a.to_path_buf());
            }
            self
        }
        fn file(mut self, f: &str) -> Self {
            let p = full(f);
            self = self.dir(p.parent().unwrap().to_str().unwrap());
            self.files.insert(p);
            self
        }
    }

    impl Probe for Fake {
        fn home(&self) -> Option<PathBuf> {
            Some(full("/Users/me"))
        }
        fn exists(&self, p: &Path) -> bool {
            self.dirs.contains(p) || self.files.contains(p)
        }
        fn is_file(&self, p: &Path) -> bool {
            self.files.contains(p)
        }
        fn names(&self, dir: &Path) -> Vec<OsString> {
            self.dirs
                .iter()
                .chain(&self.files)
                .filter(|p| p.parent() == Some(dir))
                .map(|p| p.file_name().unwrap().to_os_string())
                .collect()
        }
        fn network_fs(&self, p: &Path) -> Option<String> {
            self.mounts
                .iter()
                .find(|(at, _)| p.starts_with(at))
                .map(|(_, fs)| fs.clone())
        }
        fn env(&self, key: &str) -> Option<PathBuf> {
            self.env.get(key).cloned()
        }
    }

    fn refused(p: &str, f: &Fake) -> Refusal {
        check(&full(p), f).unwrap_err()
    }

    #[test]
    fn local_folders_pass_even_before_they_exist() {
        let f = Fake::new();
        assert_eq!(
            check(&full("/Users/me/여백"), &f).unwrap(),
            full("/Users/me/여백")
        );
        assert_eq!(
            check(&full("/Users/me/글/../여백/."), &f).unwrap(),
            full("/Users/me/여백")
        );
        assert!(
            check(&full("/Users/me/Desktop/여백"), &f).is_ok(),
            "iCloud 데스크탑이 꺼져 있으면 된다"
        );
    }

    #[test]
    fn sync_folders_are_refused() {
        let f = Fake::new()
            .dir("/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Desktop")
            .file("/Users/me/코드/.stfolder")
            .file("/Users/me/팀/.sync_1a2b.db")
            .dir("/Users/me/옛날/.dropbox");
        let cases = [
            (
                "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/여백",
                "iCloud Drive",
            ),
            ("/Users/me/Library/CloudStorage/Dropbox/여백", "Dropbox"),
            (
                "/Users/me/Library/CloudStorage/GoogleDrive-me@x.com/내 드라이브",
                "GoogleDrive",
            ),
            ("/Users/me/Desktop/여백", "iCloud(데스크탑 및 문서)"),
            ("/Users/me/Documents/여백", "iCloud(데스크탑 및 문서)"),
            ("/Users/me/Dropbox/여백", "Dropbox"),
            ("/Users/me/OneDrive - 회사/여백", "OneDrive"),
            ("/Users/me/코드/여백", "Syncthing"),
            ("/Users/me/팀/여백", "Nextcloud·ownCloud"),
            ("/Users/me/옛날", "Dropbox"),
        ];
        for (p, what) in cases {
            assert_eq!(refused(p, &f), Refusal::Synced(what.into()), "{p}");
        }
        let mut f = Fake::new();
        f.env
            .insert("OneDrive".into(), full("/Users/me/원드라이브"));
        assert_eq!(
            refused("/Users/me/원드라이브/여백", &f),
            Refusal::Synced("OneDrive".into())
        );
        assert!(
            check(&full("/Users/me/Dropboxes/여백"), &Fake::new()).is_ok(),
            "이름 앞부분만 같은 폴더는 된다"
        );
    }

    #[test]
    fn network_and_too_broad_are_refused() {
        let mut f = Fake::new().dir("/Volumes/nas");
        f.mounts.push((full("/Volumes/nas"), "smbfs".into()));
        assert_eq!(
            refused("/Volumes/nas/여백", &f),
            Refusal::Network("smbfs".into())
        );
        assert_eq!(
            refused(r"\\server\share\여백", &f),
            Refusal::Network("공유 폴더 경로".into())
        );
        assert_eq!(refused("/Users/me", &f), Refusal::TooBroad);
        assert_eq!(refused("/Users/me/", &f), Refusal::TooBroad);
        assert_eq!(refused("/", &f), Refusal::TooBroad);
        assert!(matches!(refused("여백", &f), Refusal::Invalid(_)));
        let f = Fake::new().file("/Users/me/글.txt");
        assert_eq!(refused("/Users/me/글.txt", &f), Refusal::NotFolder);
        for r in [
            Refusal::Synced("Dropbox".into()),
            Refusal::Network("nfs".into()),
            Refusal::TooBroad,
        ] {
            assert!(r.to_string().contains("골라 주세요"), "{r}");
        }
    }

    #[test]
    fn docs_beside_synced_files_are_noticed() {
        let mut f = Fake::new()
            .dir("/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Desktop")
            .dir("/Volumes/nas");
        f.mounts.push((full("/Volumes/nas"), "smbfs".into()));
        let at = |p: &str| check_doc(&full(p), &f);
        assert_eq!(
            at("/Users/me/Documents/초고.txt").unwrap_err(),
            "iCloud(데스크탑 및 문서) 동기화 폴더"
        );
        assert_eq!(
            at("/Volumes/nas/초고.txt").unwrap_err(),
            "네트워크 드라이브(smbfs)"
        );
        assert_eq!(at("/Users/me/초고.txt"), Ok(()), "홈 바로 아래 글은 된다");
        assert_eq!(at("/Users/me/여백/글/첫 글/본문.txt"), Ok(()));
    }

    /// 로컬처럼 보여도 동기화 폴더를 가리키는 링크면 거기에 기록이 생긴다
    #[cfg(unix)]
    #[test]
    fn links_into_synced_folders_are_followed() {
        let base = std::env::temp_dir().join(format!("yeobaek-link-{}", std::process::id()));
        std::fs::create_dir_all(base.join("구름")).unwrap();
        let base = base.canonicalize().unwrap();
        std::fs::write(base.join("구름/초고.txt"), "글").unwrap();
        std::os::unix::fs::symlink(base.join("구름"), base.join("글")).unwrap();
        let mut f = Fake::new().dir(base.join("구름").to_str().unwrap());
        f.mounts.push((base.join("구름"), "smbfs".into()));
        assert!(check_doc(&base.join("글/초고.txt"), &f).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn mount_table_picks_the_longest_mount_point() {
        let table = "/dev/sda1 / ext4 rw 0 0\nserver:/x /mnt/nas nfs4 rw 0 0\n//s/share /mnt/my\\040share cifs rw 0 0\n";
        assert_eq!(mount_fs(table, Path::new("/home/me")), Some("ext4".into()));
        assert_eq!(
            mount_fs(table, Path::new("/mnt/nas/여백")),
            Some("nfs4".into())
        );
        assert_eq!(
            mount_fs(table, Path::new("/mnt/my share/a")),
            Some("cifs".into())
        );
        assert_eq!(
            mount_fs(table, Path::new("/mnt/nasty")),
            Some("ext4".into())
        );
    }
}
