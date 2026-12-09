//! 4점 보정 (설계 9장). 계산·적용은 worker(vendor/warp_by_polygon.py)가 하고,
//! 여기서는 요청 형식과 배치 생성 쪽 연결만 맡는다. 테스트에서는 Warper를 가짜로 바꾼다.

use crate::error::{AppError, AppResult};
use crate::profile::WarpConfig;
use crate::worker::{WorkerManager, TIMEOUT_IDLE, TIMEOUT_PREVIEW};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// DS-03 [적용] 결과: 대표 이미지 파일명과 찍은 4점(대표 이미지 픽셀 좌표, 찍은 순서 그대로)
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WarpSpec {
    pub reference: String,
    pub points: [[f64; 2]; 4],
}

/// `warp.preview` 결과
#[derive(Debug, Clone)]
pub struct Computed {
    /// warp_params.json 내용
    pub params: Value,
    /// 대표 이미지 기준 3x3
    pub matrix: Value,
    pub output_w: i64,
    pub output_h: i64,
}

pub trait Warper: Sync {
    /// 대표 이미지와 4점으로 보정 값을 계산한다 (`warp.preview`, image=false)
    fn compute(&self, image: &Path, points: &[[f64; 2]; 4], cfg: &WarpConfig) -> AppResult<Computed>;
    /// 같은 보정 값으로 이미지들을 보정해 쓴다. 1장 끝날 때마다 `on_done(누적 장수)`.
    /// 취소되면 `CANCELLED` 오류.
    fn apply(
        &self,
        items: &[(PathBuf, PathBuf)],
        params: &Value,
        cfg: &WarpConfig,
        cancel: &AtomicBool,
        on_done: &mut dyn FnMut(usize),
    ) -> AppResult<()>;
}

pub fn preview_params(image: &Path, points: &[[f64; 2]; 4], cfg: &WarpConfig, with_image: bool) -> Value {
    json!({
        "image_path": image.to_string_lossy(),
        "points": points,
        "fit_margin": cfg.fit_margin,
        "expand": cfg.expand,
        "image": with_image,
    })
}

pub fn parse_computed(v: &Value) -> AppResult<Computed> {
    let bad = || AppError::new("INTERNAL", "worker 보정 결과 형식이 올바르지 않습니다.");
    let size = v.get("output_size").and_then(Value::as_array).ok_or_else(bad)?;
    let w = size.first().and_then(Value::as_i64).ok_or_else(bad)?;
    let h = size.get(1).and_then(Value::as_i64).ok_or_else(bad)?;
    Ok(Computed {
        params: v.get("params").cloned().filter(Value::is_object).ok_or_else(bad)?,
        matrix: v.get("matrix").cloned().ok_or_else(bad)?,
        output_w: w,
        output_h: h,
    })
}

pub struct WorkerWarper(pub Arc<WorkerManager>);

impl Warper for WorkerWarper {
    fn compute(&self, image: &Path, points: &[[f64; 2]; 4], cfg: &WarpConfig) -> AppResult<Computed> {
        let v = self
            .0
            .request("warp.preview", preview_params(image, points, cfg, false), TIMEOUT_PREVIEW)?;
        parse_computed(&v)
    }

    fn apply(
        &self,
        items: &[(PathBuf, PathBuf)],
        params: &Value,
        cfg: &WarpConfig,
        cancel: &AtomicBool,
        on_done: &mut dyn FnMut(usize),
    ) -> AppResult<()> {
        let items: Vec<Value> = items
            .iter()
            .map(|(s, d)| json!({ "src": s.to_string_lossy(), "dst": d.to_string_lossy() }))
            .collect();
        self.0.request_stream(
            "warp.apply_batch",
            json!({ "items": items, "params": params, "jpeg_quality": cfg.jpeg_quality }),
            TIMEOUT_IDLE,
            cancel,
            |ev| {
                if let Some(n) = ev.get("done").and_then(Value::as_u64) {
                    on_done(n as usize);
                }
            },
        )?;
        Ok(())
    }
}

/// 테스트용: worker 없이 보정하지 않는 배치만 만들 때
#[cfg(test)]
pub struct NoWarper;

#[cfg(test)]
impl Warper for NoWarper {
    fn compute(&self, _: &Path, _: &[[f64; 2]; 4], _: &WarpConfig) -> AppResult<Computed> {
        Err(AppError::new("WORKER_UNAVAILABLE", "worker 없음"))
    }
    fn apply(
        &self,
        _: &[(PathBuf, PathBuf)],
        _: &Value,
        _: &WarpConfig,
        _: &AtomicBool,
        _: &mut dyn FnMut(usize),
    ) -> AppResult<()> {
        Err(AppError::new("WORKER_UNAVAILABLE", "worker 없음"))
    }
}
