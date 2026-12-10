//! 실행 파일에 넣은 기본 모델 (2026-12-10 피드백: 설치 파일 없이 exe 하나로 배포)
//!
//! - release 빌드는 build.rs가 repo `models/<tool>/`를 묶어 넣는다(models.pack). debug 빌드는 비어 있다.
//! - 처음 실행할 때(또는 exe가 바뀌어 묶음이 달라졌을 때) `<리소스 폴더>\models\`로 푼다.
//!   리소스 폴더는 `%LOCALAPPDATA%\<identifier>\resources\` (사용자가 잘 들여다보지 않는 곳).
//! - 푸는 도중 실패해도 기존 폴더를 망가뜨리지 않도록 임시 폴더에 쓴 뒤 이름을 바꾼다.

use std::io;
use std::path::{Component, Path, PathBuf};

static PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/models.pack"));

const MAGIC: &[u8; 8] = b"IVSPACK1";
const STAMP_FILE: &str = "models.stamp";

struct Entry<'a> {
    path: &'a str,
    data: &'a [u8],
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("모델 묶음이 손상되었습니다: {msg}"))
}

/// (stamp, 파일들)
fn parse(pack: &[u8]) -> io::Result<(u64, Vec<Entry<'_>>)> {
    let mut pos = 0usize;
    let mut take = |n: usize| -> io::Result<&[u8]> {
        let s = pack.get(pos..pos + n).ok_or_else(|| bad("길이"))?;
        pos += n;
        Ok(s)
    };
    if take(8)? != MAGIC {
        return Err(bad("머리글"));
    }
    let stamp = u64::from_le_bytes(take(8)?.try_into().unwrap());
    let count = u32::from_le_bytes(take(4)?.try_into().unwrap());
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let n = u16::from_le_bytes(take(2)?.try_into().unwrap()) as usize;
        let path = std::str::from_utf8(take(n)?).map_err(|_| bad("경로"))?;
        let len = u64::from_le_bytes(take(8)?.try_into().unwrap()) as usize;
        let data = take(len)?;
        // 묶음 밖으로 나가는 경로는 받지 않는다
        if Path::new(path).components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(bad(path));
        }
        out.push(Entry { path, data });
    }
    Ok((stamp, out))
}

/// 기본 모델 폴더를 준비하고 경로를 돌려준다. 묶음이 비어 있으면(debug) None.
pub fn ensure_models(resource_dir: &Path) -> io::Result<Option<PathBuf>> {
    ensure_from(PACK, resource_dir)
}

fn ensure_from(pack: &[u8], resource_dir: &Path) -> io::Result<Option<PathBuf>> {
    let (stamp, entries) = parse(pack)?;
    if entries.is_empty() {
        return Ok(None);
    }
    let dir = resource_dir.join("models");
    let stamp_file = resource_dir.join(STAMP_FILE);
    let stamp_hex = format!("{stamp:016x}");
    if dir.is_dir() && std::fs::read_to_string(&stamp_file).is_ok_and(|s| s.trim() == stamp_hex) {
        return Ok(Some(dir));
    }

    std::fs::create_dir_all(resource_dir)?;
    let tmp = resource_dir.join(format!(".models_tmp_{}", std::process::id()));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    let write_all = || -> io::Result<()> {
        for e in &entries {
            let p = tmp.join(e.path);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&p, e.data)?;
        }
        Ok(())
    };
    if let Err(e) = write_all() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    let _ = std::fs::remove_file(&stamp_file);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::rename(&tmp, &dir)?;
    std::fs::write(&stamp_file, &stamp_hex)?;
    log::info!("기본 모델 {}개 파일을 풀었습니다: {}", entries.len(), dir.display());
    Ok(Some(dir))
}

// ------------------------------------------------------------------ worker (PyInstaller onedir)

/// 워커 빌드 표시 파일 (scripts/build_worker.ps1이 dist 폴더에 쓴다)
pub const BUILD_ID_FILE: &str = "BUILD_ID";

pub fn build_id(worker_dir: &Path) -> Option<String> {
    std::fs::read_to_string(worker_dir.join(BUILD_ID_FILE))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// `src` 폴더를 `dst`로 통째로 복사한다. 임시 폴더에 다 쓴 뒤 바꿔 넣으므로 중간에 실패해도
/// 기존 `dst`는 그대로다. BUILD_ID는 마지막에 쓴다. 복사한 파일 수를 돌려준다.
pub fn stage_dir(src: &Path, dst: &Path) -> io::Result<usize> {
    let parent = dst.parent().ok_or_else(|| io::Error::other("대상 폴더가 잘못되었습니다"))?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".worker_tmp_{}", std::process::id()));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    fn copy_tree(from: &Path, to: &Path, n: &mut usize) -> io::Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let (f, t) = (e.path(), to.join(e.file_name()));
            if e.file_type()?.is_dir() {
                copy_tree(&f, &t, n)?;
            } else if e.file_name() != BUILD_ID_FILE {
                std::fs::copy(&f, &t)?;
                *n += 1;
            }
        }
        Ok(())
    }
    let mut n = 0;
    if let Err(e) = copy_tree(src, &tmp, &mut n) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if dst.exists() {
        std::fs::remove_dir_all(dst)?;
    }
    std::fs::rename(&tmp, dst)?;
    if let Ok(id) = std::fs::read(src.join(BUILD_ID_FILE)) {
        std::fs::write(dst.join(BUILD_ID_FILE), id)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_dir_copies_tree_and_build_id_last() {
        let src = tempfile::tempdir().unwrap();
        let res = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(src.path().join("_internal").join("torch")).unwrap();
        std::fs::write(src.path().join("ivs_worker.exe"), b"exe").unwrap();
        std::fs::write(src.path().join("_internal").join("torch").join("a.dll"), b"dll").unwrap();
        std::fs::write(src.path().join(BUILD_ID_FILE), "20261210_1\n").unwrap();
        let dst = res.path().join("worker");
        assert_eq!(build_id(&dst), None);

        assert_eq!(stage_dir(src.path(), &dst).unwrap(), 2);
        assert_eq!(std::fs::read(dst.join("_internal").join("torch").join("a.dll")).unwrap(), b"dll");
        assert_eq!(build_id(&dst), build_id(src.path()));

        // 새 빌드: 옛 파일은 남지 않는다
        std::fs::remove_file(src.path().join("_internal").join("torch").join("a.dll")).unwrap();
        std::fs::write(src.path().join(BUILD_ID_FILE), "20261210_2").unwrap();
        stage_dir(src.path(), &dst).unwrap();
        assert!(!dst.join("_internal").join("torch").join("a.dll").exists());
        assert_eq!(build_id(&dst).as_deref(), Some("20261210_2"));
        assert_eq!(std::fs::read_dir(res.path()).unwrap().count(), 1); // 임시 폴더 없음
    }

    fn pack(stamp: u64, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut v = MAGIC.to_vec();
        v.extend_from_slice(&stamp.to_le_bytes());
        v.extend_from_slice(&(files.len() as u32).to_le_bytes());
        for (p, d) in files {
            v.extend_from_slice(&(p.len() as u16).to_le_bytes());
            v.extend_from_slice(p.as_bytes());
            v.extend_from_slice(&(d.len() as u64).to_le_bytes());
            v.extend_from_slice(d);
        }
        v
    }

    #[test]
    fn debug_build_pack_is_empty() {
        let d = tempfile::tempdir().unwrap();
        assert!(ensure_models(d.path()).unwrap().is_none());
    }

    #[test]
    fn extracts_once_and_replaces_on_new_stamp() {
        let d = tempfile::tempdir().unwrap();
        let p1 = pack(1, &[("m1/meta.json", b"{}"), ("m1/model.pt", b"abc")]);
        let dir = ensure_from(&p1, d.path()).unwrap().unwrap();
        assert_eq!(std::fs::read(dir.join("m1").join("model.pt")).unwrap(), b"abc");

        // 같은 묶음이면 다시 풀지 않는다
        std::fs::write(dir.join("m1").join("model.pt"), b"changed").unwrap();
        ensure_from(&p1, d.path()).unwrap();
        assert_eq!(std::fs::read(dir.join("m1").join("model.pt")).unwrap(), b"changed");

        // 새 exe(다른 묶음)면 통째로 바꾼다
        let p2 = pack(2, &[("m2/meta.json", b"{}")]);
        ensure_from(&p2, d.path()).unwrap();
        assert!(!dir.join("m1").exists());
        assert!(dir.join("m2").join("meta.json").is_file());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 2); // models, models.stamp (임시 폴더 없음)
    }

    #[test]
    fn rejects_corrupt_or_escaping_pack() {
        let d = tempfile::tempdir().unwrap();
        assert!(ensure_from(b"nope", d.path()).is_err());
        let mut p = pack(1, &[("a/b", b"xyz")]);
        p.truncate(p.len() - 1);
        assert!(ensure_from(&p, d.path()).is_err());
        assert!(ensure_from(&pack(1, &[("../evil", b"x")]), d.path()).is_err());
    }
}
