//! SQLite 스키마 마이그레이션 (설계 6장)
//! MIGRATIONS[i]는 schema_version i → i+1 로 올리는 SQL이다. 이미 배포한 항목은 고치지 말고 뒤에 추가한다.

pub const MIGRATIONS: &[&str] = &[
    // v1: 최초 스키마
    r#"
CREATE TABLE sites (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  is_builtin INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL
);

CREATE TABLE batches (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  name_ts TEXT NOT NULL,
  name_seq INTEGER NOT NULL DEFAULT 0,
  source_folder_name TEXT NOT NULL,
  source_folder_path TEXT,
  site_id INTEGER NOT NULL REFERENCES sites(id),
  memo TEXT NOT NULL DEFAULT '' CHECK (length(memo) <= 40),
  use_trainval INTEGER NOT NULL DEFAULT 1,
  use_test INTEGER NOT NULL DEFAULT 0,
  warp_mode TEXT NOT NULL DEFAULT 'none' CHECK (warp_mode IN ('none','applied','as_is')),
  warp_src_points TEXT,
  warp_matrix TEXT,
  warp_output_w INTEGER,
  warp_output_h INTEGER,
  warp_params TEXT,
  originals_dir TEXT,
  image_count INTEGER NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_batches_order ON batches(name_ts DESC, name_seq DESC);

CREATE TABLE images (
  id INTEGER PRIMARY KEY,
  batch_id INTEGER NOT NULL REFERENCES batches(id) ON DELETE CASCADE,
  file_name TEXT NOT NULL,
  source_file_name TEXT NOT NULL,
  sort_index INTEGER NOT NULL,
  width INTEGER NOT NULL,
  height INTEGER NOT NULL,
  label_saved INTEGER NOT NULL DEFAULT 0,
  box_count INTEGER NOT NULL DEFAULT 0,
  label_updated_at TEXT,
  label_mtime_ms INTEGER,
  label_size INTEGER,
  label_error TEXT,
  UNIQUE (batch_id, file_name)
);
CREATE INDEX idx_images_batch ON images(batch_id, sort_index);

-- Phase 2 (1차에서는 쓰지 않음)
CREATE TABLE training_runs (
  id INTEGER PRIMARY KEY,
  model_key TEXT NOT NULL,
  sites_json TEXT NOT NULL,
  trainval_batches_json TEXT NOT NULL,
  test_batches_json TEXT NOT NULL,
  status TEXT NOT NULL,
  started_at TEXT,
  finished_at TEXT,
  output_dir TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE exports (
  id INTEGER PRIMARY KEY,
  created_at TEXT NOT NULL,
  model_key TEXT NOT NULL,
  sites_json TEXT NOT NULL,
  batches_json TEXT NOT NULL,
  thresholds_json TEXT,
  folder_path TEXT NOT NULL
);
"#,
    // v2: 전체 추론 결과(검토 대기). 미저장 이미지에만 두고, 저장하면 지운다 (7.5 ⑤, 2026-12-09)
    r#"
ALTER TABLE images ADD COLUMN proposal TEXT;
"#,
];
