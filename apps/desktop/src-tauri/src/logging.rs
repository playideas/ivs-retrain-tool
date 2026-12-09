//! 앱 로그: logs\app_YYYYMMDD.log, 최근 30일만 보관 (설계 13장)

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const KEEP_DAYS: i64 = 30;

struct FileLogger {
    dir: PathBuf,
    prefix: &'static str,
    lock: Mutex<()>,
}

impl log::Log for FileLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        // 우리 코드는 Info(디버그 빌드는 Debug)까지, 외부 라이브러리는 Warn 이상만
        let ours = metadata.target().starts_with("ivs_retrain");
        let max = if !ours {
            log::Level::Warn
        } else if cfg!(debug_assertions) {
            log::Level::Debug
        } else {
            log::Level::Info
        };
        metadata.level() <= max
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = chrono::Local::now();
        let file = self
            .dir
            .join(format!("{}_{}.log", self.prefix, now.format("%Y%m%d")));
        let line = format!(
            "{} {:<5} [{}] {}\n",
            now.format("%Y-%m-%d %H:%M:%S%.3f"),
            record.level(),
            record.target(),
            record.args()
        );
        let _g = self.lock.lock();
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(file) {
            let _ = f.write_all(line.as_bytes());
        }
        #[cfg(debug_assertions)]
        eprint!("{line}");
    }

    fn flush(&self) {}
}

pub fn init(dir: PathBuf) {
    cleanup(&dir);
    let logger = Box::new(FileLogger {
        dir,
        prefix: "app",
        lock: Mutex::new(()),
    });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(if cfg!(debug_assertions) {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        });
    }
}

/// 30일 지난 로그 삭제 (app_*.log, worker_*.log)
fn cleanup(dir: &PathBuf) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let cutoff = chrono::Local::now().date_naive() - chrono::Duration::days(KEEP_DAYS);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".log") else {
            continue;
        };
        let Some(date) = stem.rsplit('_').next() else {
            continue;
        };
        if let Ok(d) = chrono::NaiveDate::parse_from_str(date, "%Y%m%d") {
            if d < cutoff {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}
