//! 초도 라벨링 모델 저장소 (설계 11.2)
//!
//! - 기본 제공: 설치 폴더 `resources\models\<model_id>\` (디버그 빌드는 레포 `models\<tool>\`도 본다)
//! - 학습: `<데이터 루트>\.internal\models\<model_id>\`
//! - UI에는 id·이름·학습 일시·구분·설명만 준다. 경로는 이 모듈 밖으로 내보내지 않는다.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
pub struct Meta {
    pub id: String,
    pub tool: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub trained_at: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "default_weights")]
    pub weights: String,
    /// 개소 전용 모델(셀찍힘 개소별 Fault)이면 그 개소 이름
    #[serde(default)]
    pub site: Option<String>,
}

fn default_weights() -> String {
    "model.pt".into()
}

/// UI에 보내는 모델 항목 (경로 없음)
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    pub id: String,
    pub label: String,
    pub trained_at: String,
    /// bundled | trained
    pub source: &'static str,
    pub description: Option<String>,
    /// 개소 전용 모델이면 개소 이름. 없으면 모든 개소에 쓴다.
    pub site: Option<String>,
}

impl ModelEntry {
    /// 이 개소의 배치에 쓸 수 있는 모델인가 (개소가 없는 모델은 어디든)
    pub fn fits_site(&self, site: &str) -> bool {
        self.site.as_deref().map_or(true, |s| s == site)
    }
}

#[derive(Debug, Clone)]
pub struct ModelLocation {
    pub entry: ModelEntry,
    pub dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ModelStore {
    /// (폴더, 구분). 뒤에 있는 위치가 같은 id를 덮어쓴다(학습이 마지막)
    roots: Vec<(PathBuf, &'static str)>,
    tool: String,
}

impl ModelStore {
    pub fn new(tool: &str, bundled: Vec<PathBuf>, trained: PathBuf) -> Self {
        let mut roots: Vec<(PathBuf, &'static str)> =
            bundled.into_iter().map(|p| (p, "bundled")).collect();
        roots.push((trained, "trained"));
        ModelStore {
            roots,
            tool: tool.to_string(),
        }
    }

    /// 두 위치를 훑어 목록을 만든다. 쓸 수 없는 폴더는 빼고 사유는 로그에만 남긴다.
    pub fn scan(&self) -> Vec<ModelLocation> {
        let mut by_id: HashMap<String, ModelLocation> = HashMap::new();
        for (root, source) in &self.roots {
            let Ok(rd) = std::fs::read_dir(root) else {
                continue;
            };
            for e in rd.flatten() {
                let dir = e.path();
                if !dir.is_dir() {
                    continue;
                }
                match read_meta(&dir) {
                    Ok(meta) if meta.tool != self.tool => {
                        log::debug!("다른 도구의 모델 제외: {}", dir.display());
                    }
                    Ok(meta) => {
                        let entry = ModelEntry {
                            label: if meta.label.is_empty() {
                                meta.id.clone()
                            } else {
                                meta.label.clone()
                            },
                            id: meta.id,
                            trained_at: meta.trained_at,
                            source,
                            description: meta.description.filter(|d| !d.trim().is_empty()),
                            site: meta.site.filter(|s| !s.trim().is_empty()),
                        };
                        // 같은 id: 기본 제공끼리는 먼저 찾은 것, 학습 쪽은 항상 우선
                        if *source == "trained" || !by_id.contains_key(&entry.id) {
                            by_id.insert(entry.id.clone(), ModelLocation { entry, dir });
                        }
                    }
                    Err(why) => log::warn!("모델 폴더 제외 {}: {why}", dir.display()),
                }
            }
        }
        let mut list: Vec<ModelLocation> = by_id.into_values().collect();
        list.sort_by(|a, b| {
            b.entry
                .trained_at
                .cmp(&a.entry.trained_at)
                .then_with(|| a.entry.id.cmp(&b.entry.id))
        });
        list
    }

    /// site가 있으면 그 개소에 쓸 수 있는 모델만
    pub fn list(&self, site: Option<&str>) -> Vec<ModelEntry> {
        self.scan()
            .into_iter()
            .map(|m| m.entry)
            .filter(|e| site.map_or(true, |s| e.fits_site(s)))
            .collect()
    }

    pub fn find(&self, id: &str) -> Option<ModelLocation> {
        self.scan().into_iter().find(|m| m.entry.id == id)
    }
}

fn read_meta(dir: &Path) -> Result<Meta, String> {
    let text =
        std::fs::read_to_string(dir.join("meta.json")).map_err(|_| "meta.json 없음".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let meta: Meta = serde_json::from_str(text).map_err(|e| format!("meta.json 해석 실패: {e}"))?;
    if !dir.join(&meta.weights).is_file() {
        return Err(format!("가중치 파일 없음: {}", meta.weights));
    }
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn put(root: &Path, id: &str, tool: &str, at: &str, weights: bool) {
        let d = root.join(id);
        fs::create_dir_all(&d).unwrap();
        fs::write(
            d.join("meta.json"),
            format!(r#"{{"id":"{id}","tool":"{tool}","model_key":"CellKFD","label":"모델 {id}","trained_at":"{at}","source":"x","weights":"model.pt"}}"#),
        )
        .unwrap();
        if weights {
            fs::write(d.join("model.pt"), b"pt").unwrap();
        }
    }

    #[test]
    fn scan_filters_and_prefers_trained() {
        let b = tempfile::tempdir().unwrap();
        let t = tempfile::tempdir().unwrap();
        put(b.path(), "a", "cell", "2026-11-20T14:02:15", true);
        put(b.path(), "dup", "cell", "2026-11-01T00:00:00", true);
        put(b.path(), "other", "sorting", "2026-12-01T00:00:00", true); // 다른 도구
        put(b.path(), "noweights", "cell", "2026-12-01T00:00:00", false); // 가중치 없음
        fs::create_dir_all(b.path().join("broken")).unwrap();
        fs::write(b.path().join("broken").join("meta.json"), "{").unwrap(); // 깨짐
        put(t.path(), "dup", "cell", "2026-12-05T09:00:00", true); // 같은 id → 학습 우선

        let store = ModelStore::new("cell", vec![b.path().into()], t.path().into());
        let list = store.list(None);
        assert_eq!(
            list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["dup", "a"]
        ); // 최신순
        assert_eq!(list[0].source, "trained");
        assert_eq!(list[1].source, "bundled");
        assert_eq!(store.find("dup").unwrap().dir, t.path().join("dup"));
        assert!(store.find("other").is_none());
        // 직렬화 결과에 경로가 없다
        let json = serde_json::to_string(&list).unwrap();
        assert!(!json.contains(&b.path().to_string_lossy().replace('\\', "\\\\")));
        assert!(json.contains("\"trainedAt\""));
    }

    #[test]
    fn list_filters_by_site() {
        let b = tempfile::tempdir().unwrap();
        put(b.path(), "kfd", "cell", "2026-12-01T00:00:00", true);
        for (id, site) in [("au", "Anode Cup Upper"), ("cl", "Cathode Cup Lower")] {
            put(b.path(), id, "cell", "2026-12-02T00:00:00", true);
            let m = b.path().join(id).join("meta.json");
            let text = fs::read_to_string(&m).unwrap().replace("}", &format!(r#","site":"{site}"}}"#));
            fs::write(&m, text).unwrap();
        }
        let t = tempfile::tempdir().unwrap();
        let store = ModelStore::new("cell", vec![b.path().into()], t.path().into());
        let ids = |site| {
            let mut v: Vec<String> = store.list(site).into_iter().map(|m| m.id).collect();
            v.sort();
            v
        };
        assert_eq!(ids(None), vec!["au", "cl", "kfd"]);
        assert_eq!(ids(Some("Anode Cup Upper")), vec!["au", "kfd"]);
        assert_eq!(ids(Some("Bottom")), vec!["kfd"]);
    }
}
