//! 배치 이름 규칙 (설계 7.2)
//! - [배치 생성]을 누른 시각 YYYY-MM-DD_HHMMSS
//! - 폴더 1개면 접미사 없음, 2개 이상이면 _1, _2…
//! - 이름이 이미 있으면 다음 초로 밀어서 유일하게

use crate::error::{AppError, AppResult};
use chrono::NaiveDateTime;

pub const TS_FMT: &str = "%Y-%m-%d_%H%M%S";

#[derive(Debug, Clone, PartialEq)]
pub struct BatchName {
    pub name: String,
    pub ts: String,
    pub seq: i64,
}

pub fn names_for(ts: &str, count: usize) -> Vec<BatchName> {
    if count <= 1 {
        vec![BatchName {
            name: ts.to_string(),
            ts: ts.to_string(),
            seq: 0,
        }]
    } else {
        (1..=count)
            .map(|i| BatchName {
                name: format!("{ts}_{i}"),
                ts: ts.to_string(),
                seq: i as i64,
            })
            .collect()
    }
}

/// count개 이름을 만든다. 하나라도 이미 있으면 1초씩 밀어서 전체를 다시 만든다.
pub fn propose(
    pressed_ts: &str,
    count: usize,
    exists: impl Fn(&str) -> bool,
) -> AppResult<Vec<BatchName>> {
    let mut t = NaiveDateTime::parse_from_str(pressed_ts, TS_FMT)
        .map_err(|_| AppError::new("INVALID_PARAMS", "배치 이름 시각 형식이 올바르지 않습니다."))?;
    for _ in 0..3600 {
        let ts = t.format(TS_FMT).to_string();
        let names = names_for(&ts, count);
        if names.iter().all(|n| !exists(&n.name)) {
            return Ok(names);
        }
        t += chrono::Duration::seconds(1);
    }
    Err(AppError::new(
        "NAME_EXHAUSTED",
        "배치 이름을 만들 수 없습니다.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_multi() {
        let one = propose("2026-11-26_181500", 1, |_| false).unwrap();
        assert_eq!(one[0].name, "2026-11-26_181500");
        assert_eq!(one[0].seq, 0);
        let three = propose("2026-11-26_181500", 3, |_| false).unwrap();
        assert_eq!(
            three.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            [
                "2026-11-26_181500_1",
                "2026-11-26_181500_2",
                "2026-11-26_181500_3"
            ]
        );
    }

    #[test]
    fn collision_shifts_second() {
        let r = propose("2026-11-26_181559", 2, |n| n == "2026-11-26_181559_2").unwrap();
        assert_eq!(r[0].name, "2026-11-26_181600_1");
        assert_eq!(r[0].ts, "2026-11-26_181600");
    }
}
