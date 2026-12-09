//! 데이터 루트와 파일 레이아웃 (설계 5장)

use std::path::{Path, PathBuf};

pub const INTERNAL_DIR: &str = ".internal";
pub const TMP_PREFIX: &str = ".tmp_";

#[derive(Debug, Clone)]
pub struct DataPaths {
    pub root: PathBuf,
}

impl DataPaths {
    /// 데이터 루트는 C:\IVS\<tool>\ 고정이다(설계 5장 [결정]).
    /// 디버그 빌드에서만 IVS_DATA_ROOT 환경 변수로 바꿀 수 있다(개발·테스트용).
    pub fn for_tool(tool: &str) -> Self {
        #[cfg(debug_assertions)]
        if let Ok(p) = std::env::var("IVS_DATA_ROOT") {
            if !p.trim().is_empty() {
                return Self {
                    root: PathBuf::from(p),
                };
            }
        }
        Self {
            root: PathBuf::from(format!("C:\\IVS\\{tool}")),
        }
    }

    #[cfg(test)]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn db_file(&self) -> PathBuf {
        self.root.join("ivs.db")
    }
    pub fn batches(&self) -> PathBuf {
        self.root.join("batches")
    }
    pub fn batch_dir(&self, name: &str) -> PathBuf {
        self.batches().join(name)
    }
    pub fn batch_tmp_dir(&self, name: &str) -> PathBuf {
        self.batches().join(format!("{TMP_PREFIX}{name}"))
    }
    pub fn examples(&self) -> PathBuf {
        self.root.join("examples")
    }
    pub fn exports(&self) -> PathBuf {
        self.root.join("exports")
    }
    pub fn runs(&self) -> PathBuf {
        self.root.join("runs")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn internal(&self) -> PathBuf {
        self.root.join(INTERNAL_DIR)
    }
    pub fn originals(&self) -> PathBuf {
        self.internal().join("originals")
    }
    pub fn internal_models(&self) -> PathBuf {
        self.internal().join("models")
    }

    /// 필요한 폴더를 만들고 .internal에 숨김 속성을 건다.
    pub fn ensure(&self) -> std::io::Result<()> {
        for d in [
            self.batches(),
            self.examples(),
            self.exports(),
            self.runs(),
            self.logs(),
            self.originals(),
            self.internal_models(),
        ] {
            std::fs::create_dir_all(d)?;
        }
        set_hidden(&self.internal());
        Ok(())
    }

    /// 지난 실행에서 중단된 임시 폴더(.tmp_*)를 지운다.
    pub fn cleanup_tmp(&self) {
        for dir in [self.batches(), self.originals()] {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with(TMP_PREFIX) {
                    match std::fs::remove_dir_all(e.path()) {
                        Ok(_) => log::warn!("중단된 임시 폴더 정리: {}", e.path().display()),
                        Err(err) => {
                            log::error!("임시 폴더 정리 실패 {}: {err}", e.path().display())
                        }
                    }
                }
            }
        }
    }

    /// path가 데이터 루트 안에 있는지
    pub fn contains(&self, path: &Path) -> bool {
        let norm = |p: &Path| {
            p.to_string_lossy()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase()
        };
        let root = norm(&self.root);
        let p = norm(path);
        p == root || p.starts_with(&format!("{root}\\"))
    }
}

#[cfg(windows)]
fn set_hidden(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_FLAGS_AND_ATTRIBUTES,
        INVALID_FILE_ATTRIBUTES,
    };
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let cur = GetFileAttributesW(PCWSTR(wide.as_ptr()));
        if cur == INVALID_FILE_ATTRIBUTES {
            return;
        }
        if cur & FILE_ATTRIBUTE_HIDDEN.0 == 0 {
            if let Err(e) = SetFileAttributesW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(cur | FILE_ATTRIBUTE_HIDDEN.0),
            ) {
                log::warn!("숨김 속성 설정 실패 {}: {e}", path.display());
            }
        }
    }
}

#[cfg(not(windows))]
fn set_hidden(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_checks_prefix_by_component() {
        let p = DataPaths::at("C:\\IVS\\cell");
        assert!(p.contains(Path::new("C:\\IVS\\cell\\batches\\a")));
        assert!(p.contains(Path::new("c:/ivs/cell")));
        assert!(!p.contains(Path::new("C:\\IVS\\cell2\\x")));
        assert!(!p.contains(Path::new("D:\\data")));
    }
}
