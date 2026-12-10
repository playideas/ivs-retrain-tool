//! 첫 실행 바탕화면 바로가기 (2026-12-10)
//!
//! - 릴리스 배포 폴더(exe 옆에 `worker\`가 있음)에서 실행했을 때만 묻는다.
//! - 답은 exe 경로별로 `%LOCALAPPDATA%\<identifier>\shortcut.json`에 남기고 다시 묻지 않는다.
//! - 바로가기 이름은 버전 없이 도구별로 고정(`<productName>.lnk`)이다. 새 버전 폴더에서 실행했는데
//!   기존 바로가기가 다른 exe를 가리키면 새 버전으로 바꿀지 묻는다.
//! - .lnk는 COM(IShellLinkW)으로 만들고, 바탕화면 경로는 SHGetKnownFolderPath로 구한다.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// 물어볼 내용
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OfferKind {
    /// 바로가기가 없다 → 만들까요?
    Create,
    /// 같은 이름의 바로가기가 다른 exe를 가리킨다 → 새 버전으로 바꿀까요?
    Update,
}

/// 이미 답했으면 묻지 않는다. 바로가기가 이 exe를 가리키면 묻지 않는다.
/// `existing`: 바로가기가 있으면 Some(대상 경로, 못 읽었으면 빈 경로)
pub fn offer_kind(answered: bool, existing: Option<&Path>, exe: &Path) -> Option<OfferKind> {
    if answered {
        return None;
    }
    match existing {
        None => Some(OfferKind::Create),
        Some(target) if same_path(target, exe) => None,
        Some(_) => Some(OfferKind::Update),
    }
}

/// Windows 경로 비교: 대소문자·구분자 차이는 무시한다
fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    !a.as_os_str().is_empty() && norm(a) == norm(b)
}

/// exe 경로별 답 (true = 만들기/바꾸기, false = 아니요)
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Answers {
    #[serde(default)]
    pub answers: BTreeMap<String, bool>,
}

impl Answers {
    fn key(exe: &Path) -> String {
        exe.to_string_lossy().replace('/', "\\").to_lowercase()
    }

    /// 파일이 없거나 깨졌으면 빈 목록 (다시 묻게 된다)
    pub fn load(file: &Path) -> Answers {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn contains(&self, exe: &Path) -> bool {
        self.answers.contains_key(&Self::key(exe))
    }

    pub fn record(&mut self, exe: &Path, accepted: bool) {
        self.answers.insert(Self::key(exe), accepted);
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(io::Error::other)?)?;
        std::fs::rename(&tmp, file)
    }
}

/// 바로가기 대상 판단에 필요한 경로
#[derive(Debug, Clone)]
pub struct Ctx {
    pub exe: PathBuf,
    pub lnk: PathBuf,
    pub answers_file: PathBuf,
    pub name: String,
}

impl Ctx {
    /// 릴리스 빌드이고 exe 옆에 worker가 있을 때만 Some
    pub fn detect(product_name: &str, local_data_dir: &Path) -> Option<Ctx> {
        if cfg!(debug_assertions) {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        let worker = exe.parent()?.join("worker").join(crate::worker::WORKER_EXE);
        if !worker.is_file() {
            return None;
        }
        let desktop = match win::desktop_dir() {
            Ok(d) => d,
            Err(e) => {
                log::warn!("바탕화면 경로를 찾지 못했습니다: {e}");
                return None;
            }
        };
        Some(Ctx {
            exe,
            lnk: desktop.join(format!("{product_name}.lnk")),
            answers_file: local_data_dir.join("shortcut.json"),
            name: product_name.to_string(),
        })
    }

    pub fn offer(&self) -> Option<OfferKind> {
        let answered = Answers::load(&self.answers_file).contains(&self.exe);
        let existing = if self.lnk.is_file() {
            Some(win::read_target(&self.lnk).unwrap_or_else(|e| {
                log::warn!("바로가기 대상을 읽지 못했습니다 {}: {e}", self.lnk.display());
                PathBuf::new()
            }))
        } else {
            None
        };
        offer_kind(answered, existing.as_deref(), &self.exe)
    }

    /// 답을 반영한다. 만들기에 실패하면 답을 남기지 않는다(다음 실행 때 다시 묻는다).
    pub fn answer(&self, accept: bool) -> io::Result<()> {
        if accept {
            win::write_link(&self.lnk, &self.exe, &self.name)?;
            log::info!("바탕화면 바로가기 저장: {} → {}", self.lnk.display(), self.exe.display());
        } else {
            log::info!("바탕화면 바로가기 거절: {}", self.exe.display());
        }
        let mut answers = Answers::load(&self.answers_file);
        answers.record(&self.exe, accept);
        answers.save(&self.answers_file)
    }
}

mod win {
    use std::ffi::OsString;
    use std::io;
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT,
    };

    fn io_err(e: windows::core::Error) -> io::Error {
        io::Error::other(e.message())
    }

    /// 이 스레드에서 COM을 쓰는 동안만 초기화한다
    struct Com(bool);
    impl Com {
        fn init() -> Com {
            // S_OK/S_FALSE면 짝을 맞춰 해제한다. 이미 다른 방식으로 초기화된 스레드면 그대로 쓴다.
            Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// 현재 사용자의 바탕화면 (OneDrive로 옮긴 바탕화면도 따라간다)
    pub fn desktop_dir() -> io::Result<PathBuf> {
        unsafe {
            let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).map_err(io_err)?;
            let wide = p.as_wide().to_vec();
            CoTaskMemFree(Some(p.0 as *const _));
            Ok(PathBuf::from(OsString::from_wide(&wide)))
        }
    }

    pub fn read_target(lnk: &Path) -> io::Result<PathBuf> {
        let _com = Com::init();
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
            let file: IPersistFile = link.cast().map_err(io_err)?;
            file.Load(&HSTRING::from(lnk), STGM_READ).map_err(io_err)?;
            let mut buf = vec![0u16; 32768];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).map_err(io_err)?;
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Ok(PathBuf::from(OsString::from_wide(&buf[..len])))
        }
    }

    /// 대상·작업 폴더·아이콘을 exe 기준으로 쓴다. 같은 이름이 있으면 덮어쓴다.
    pub fn write_link(lnk: &Path, exe: &Path, description: &str) -> io::Result<()> {
        let _com = Com::init();
        let dir = exe.parent().unwrap_or(exe);
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
            link.SetPath(&HSTRING::from(exe)).map_err(io_err)?;
            link.SetWorkingDirectory(&HSTRING::from(dir)).map_err(io_err)?;
            link.SetIconLocation(&HSTRING::from(exe), 0).map_err(io_err)?;
            link.SetDescription(&HSTRING::from(description)).map_err(io_err)?;
            let file: IPersistFile = link.cast().map_err(io_err)?;
            file.Save(&HSTRING::from(lnk), true).map_err(io_err)?;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn write_then_read_link() {
            let d = tempfile::tempdir().unwrap();
            let exe = std::env::current_exe().unwrap();
            let lnk = d.path().join("테스트 도구.lnk");
            write_link(&lnk, &exe, "테스트").unwrap();
            assert!(lnk.is_file());
            assert!(super::super::same_path(&read_target(&lnk).unwrap(), &exe));
            // 덮어쓰기
            let other = exe.parent().unwrap().join("다른.exe");
            write_link(&lnk, &other, "테스트").unwrap();
            assert!(super::super::same_path(&read_target(&lnk).unwrap(), &other));
        }

        #[test]
        fn desktop_exists() {
            assert!(desktop_dir().unwrap().is_absolute());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decides_offer() {
        let exe = Path::new(r"C:\Tools\IVS_Cell_0.2.0\ivs-cell.exe");
        let old = Path::new(r"C:\Tools\IVS_Cell_0.1.0\ivs-cell.exe");
        assert_eq!(offer_kind(false, None, exe), Some(OfferKind::Create));
        assert_eq!(offer_kind(false, Some(old), exe), Some(OfferKind::Update));
        assert_eq!(offer_kind(false, Some(Path::new("")), exe), Some(OfferKind::Update)); // 대상 못 읽음
        assert_eq!(offer_kind(false, Some(Path::new(r"c:/tools/ivs_cell_0.2.0/IVS-CELL.EXE")), exe), None);
        assert_eq!(offer_kind(true, None, exe), None);
        assert_eq!(offer_kind(true, Some(old), exe), None);
    }

    #[test]
    fn answers_by_exe_path() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("sub").join("shortcut.json");
        let a = Path::new(r"C:\Tools\IVS_Cell_0.1.0\ivs-cell.exe");
        let b = Path::new(r"C:\Tools\IVS_Cell_0.2.0\ivs-cell.exe");
        assert!(!Answers::load(&f).contains(a));
        let mut s = Answers::load(&f);
        s.record(a, false);
        s.save(&f).unwrap();
        let s = Answers::load(&f);
        assert!(s.contains(Path::new(r"c:\tools\ivs_cell_0.1.0\IVS-CELL.exe")));
        assert!(!s.contains(b));
        std::fs::write(&f, "{").unwrap();
        assert!(!Answers::load(&f).contains(a)); // 깨진 파일은 빈 목록
    }
}
