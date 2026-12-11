//! 초도 라벨링 모델 저장소 (설계 11.2)
//!
//! - 기본 제공: exe에 넣은 모델을 푼 `%LOCALAPPDATA%\<identifier>\resources\models\<model_id>\`
//!   (resources.rs, 디버그 빌드는 레포 `models\<tool>\`를 본다)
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
    /// 프로파일 models[].key (모델 종류). 없으면 id로 따로 묶는다
    #[serde(default)]
    pub model_key: Option<String>,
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
    /// 모델 종류 (프로파일 models[].key). 모델 선택 메뉴가 이 값으로 묶는다
    pub model_key: String,
    pub label: String,
    pub trained_at: String,
    /// bundled | trained
    pub source: &'static str,
    pub description: Option<String>,
    /// 개소 전용으로 학습한 모델이면 개소 이름 (참고용: 목록·추론은 개소와 상관없이 쓴다)
    pub site: Option<String>,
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
                            model_key: meta
                                .model_key
                                .filter(|k| !k.trim().is_empty())
                                .unwrap_or_else(|| meta.id.clone()),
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

    /// 이 도구의 모델 전부 (배치 개소와 상관없이)
    pub fn list(&self) -> Vec<ModelEntry> {
        self.scan().into_iter().map(|m| m.entry).collect()
    }

    pub fn find(&self, id: &str) -> Option<ModelLocation> {
        self.scan().into_iter().find(|m| m.entry.id == id)
    }

    /// 정보 보기: 언제 어떤 데이터로 학습했는지 (meta.json에서. 경로는 내보내지 않는다)
    pub fn info(&self, id: &str) -> Option<ModelInfo> {
        let loc = self.find(id)?;
        let text = std::fs::read_to_string(loc.dir.join("meta.json")).ok()?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        Some(info_from_meta(loc.entry, &v))
    }
}

/// 학습에 쓴 배치 하나
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainBatchInfo {
    pub name: String,
    /// 배치를 만든 원본 폴더 이름
    pub source_folder: Option<String>,
    pub site: Option<String>,
    /// 학습에 쓴(저장된) 이미지 수
    pub images: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    #[serde(flatten)]
    pub entry: ModelEntry,
    /// 학습할 때 고른 개소
    pub sites: Vec<String>,
    pub trainval: Vec<TrainBatchInfo>,
    pub test: Vec<TrainBatchInfo>,
}

/// meta.json → 정보. `train_data`(배치별 원본 폴더·개소·이미지 수)가 없는 예전 모델은
/// `train_batches`·`test_batches`의 이름만 쓴다.
pub fn info_from_meta(entry: ModelEntry, v: &serde_json::Value) -> ModelInfo {
    let strs = |key: &str| -> Vec<String> {
        v.get(key)
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
            .unwrap_or_default()
    };
    let text = |b: &serde_json::Value, k: &str| {
        b.get(k)
            .and_then(|x| x.as_str())
            .filter(|t| !t.is_empty())
            .map(String::from)
    };
    let batches = |data_key: &str, names_key: &str| -> Vec<TrainBatchInfo> {
        match v
            .get("train_data")
            .and_then(|d| d.get(data_key))
            .and_then(|x| x.as_array())
        {
            Some(list) => list
                .iter()
                .filter_map(|b| {
                    Some(TrainBatchInfo {
                        name: text(b, "name")?,
                        source_folder: text(b, "source_folder"),
                        site: text(b, "site"),
                        images: b.get("images").and_then(|x| x.as_u64()),
                    })
                })
                .collect(),
            None => strs(names_key)
                .into_iter()
                .map(|name| TrainBatchInfo {
                    name,
                    ..Default::default()
                })
                .collect(),
        }
    };
    ModelInfo {
        sites: strs("train_sites"),
        trainval: batches("trainval", "train_batches"),
        test: batches("test", "test_batches"),
        entry,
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
        let list = store.list();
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
    fn info_reads_train_data_or_names() {
        let b = tempfile::tempdir().unwrap();
        let patch = |id: &str, extra: &str| {
            let m = b.path().join(id).join("meta.json");
            let text = fs::read_to_string(&m).unwrap();
            let text = format!("{},{extra}}}", text.trim_end().trim_end_matches('}'));
            fs::write(&m, text).unwrap();
        };
        put(b.path(), "new", "cell", "2026-12-11T10:00:00", true);
        patch(
            "new",
            r#""train_sites":["Bottom"],"train_batches":["b1"],"train_data":{"trainval":[{"name":"b1","source_folder":"0101_lot","site":"Bottom","images":40}],"test":[{"name":"b2","source_folder":"","site":"Bottom","images":10}]}"#,
        );
        put(b.path(), "old", "cell", "2026-12-10T10:00:00", true);
        patch("old", r#""train_batches":["b1","b3"],"test_batches":["b2"]"#);
        let t = tempfile::tempdir().unwrap();
        let store = ModelStore::new("cell", vec![b.path().into()], t.path().into());

        let i = store.info("new").unwrap();
        assert_eq!(i.entry.model_key, "CellKFD");
        assert_eq!(i.sites, vec!["Bottom"]);
        assert_eq!(
            i.trainval,
            vec![TrainBatchInfo {
                name: "b1".into(),
                source_folder: Some("0101_lot".into()),
                site: Some("Bottom".into()),
                images: Some(40)
            }]
        );
        assert_eq!(i.test[0].source_folder, None); // 빈 문자열은 없음으로
        let o = store.info("old").unwrap();
        let names: Vec<&str> = o.trainval.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["b1", "b3"]);
        assert_eq!(o.trainval[0].images, None);
        assert_eq!(o.test[0].name, "b2");
        assert!(store.info("none").is_none());
    }

    #[test]
    fn list_ignores_site() {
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
        let mut list = store.list();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        let ids: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["au", "cl", "kfd"]); // 개소 전용 모델도 모두 나온다
        assert_eq!(list[0].site.as_deref(), Some("Anode Cup Upper"));
        assert_eq!(list[2].site, None);
    }
}
