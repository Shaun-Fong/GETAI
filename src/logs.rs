//! In-memory launcher activity log for the UI preview. Nothing is written to
//! disk yet; the backend will replace this store when real logging lands.

use chrono::{Local, TimeDelta};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Success,
    Warn,
    Error,
}

impl LogLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Success => "OK",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub time: String,
    pub level: LogLevel,
    pub source: String,
    pub message: String,
}

impl LogEntry {
    /// One-line representation used by the per-row copy button.
    pub fn plain_text(&self) -> String {
        format!(
            "[{}] [{}] [{}] {}",
            self.time,
            self.level.label(),
            self.source,
            self.message
        )
    }
}

pub struct LogBook {
    entries: Vec<LogEntry>,
}

impl LogBook {
    pub fn demo(version: &str, branch_count: usize) -> Self {
        let mut book = Self::default();
        book.push_at(6, LogLevel::Info, "APP", format!("Vic v{version} 启动"));
        book.push_at(
            5,
            LogLevel::Info,
            "CORE",
            format!("已载入 {branch_count} 个 Victory 分支"),
        );
        book.push_at(
            5,
            LogLevel::Success,
            "CORE",
            "活动配置已恢复：ShaunFong/Victory v2.8.1",
        );
        book.push_at(
            4,
            LogLevel::Error,
            "UPDATE",
            "更新检查失败：release 源连接超时，已自动重试",
        );
        book.push_at(2, LogLevel::Info, "UPDATE", "检测到启动器新版本 v1.0.1");
        book.push_at(1, LogLevel::Info, "UI", "使用深色主题");
        book.push_at(0, LogLevel::Info, "CORE", "启动器已就绪，等待操作");
        book
    }

    pub fn push(&mut self, level: LogLevel, source: &str, message: impl Into<String>) {
        self.entries.push(LogEntry {
            time: stamp(0),
            level,
            source: source.to_owned(),
            message: message.into(),
        });
        if self.entries.len() > 400 {
            let excess = self.entries.len() - 400;
            self.entries.drain(0..excess);
        }
    }

    pub fn entries(&self) -> &[LogEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn push_at(
        &mut self,
        seconds_ago: i64,
        level: LogLevel,
        source: &str,
        message: impl Into<String>,
    ) {
        self.entries.push(LogEntry {
            time: stamp(seconds_ago),
            level,
            source: source.to_owned(),
            message: message.into(),
        });
    }
}

impl Default for LogBook {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

fn stamp(seconds_ago: i64) -> String {
    (Local::now() - TimeDelta::seconds(seconds_ago))
        .format("%H:%M:%S")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_has_useful_launcher_entries() {
        let book = LogBook::demo("1.0.0", 5);

        assert_eq!(book.len(), 7);
        assert!(book.entries().iter().any(|entry| entry.source == "APP"));
        assert!(book
            .entries()
            .iter()
            .any(|entry| entry.message.contains("Vic v1.0.0")));
        assert!(book
            .entries()
            .iter()
            .any(|entry| entry.message.contains("5 个 Victory 分支")));
        assert!(book
            .entries()
            .iter()
            .any(|entry| entry.level == LogLevel::Success));
        assert!(book
            .entries()
            .iter()
            .any(|entry| entry.level == LogLevel::Error));
        assert!(book.entries().iter().all(|entry| {
            let parts: Vec<_> = entry.time.split(':').collect();
            parts.len() == 3
                && parts
                    .iter()
                    .all(|part| part.len() == 2 && part.parse::<u8>().is_ok())
        }));
    }

    #[test]
    fn log_entries_are_capped_without_losing_the_newest() {
        let mut book = LogBook::default();
        for index in 0..405 {
            book.push(LogLevel::Info, "TEST", format!("entry {index}"));
        }

        assert_eq!(book.len(), 400);
        assert_eq!(book.entries()[0].message, "entry 5");
        assert_eq!(book.entries()[399].message, "entry 404");
    }

    #[test]
    fn clear_removes_every_entry() {
        let mut book = LogBook::demo("1.0.0", 3);
        assert!(!book.is_empty());
        book.clear();
        assert!(book.is_empty());
        assert_eq!(book.len(), 0);
    }

    #[test]
    fn level_labels_are_stable() {
        assert_eq!(LogLevel::Info.label(), "INFO");
        assert_eq!(LogLevel::Success.label(), "OK");
        assert_eq!(LogLevel::Warn.label(), "WARN");
        assert_eq!(LogLevel::Error.label(), "ERROR");
    }

    #[test]
    fn plain_text_includes_every_visible_column() {
        let entry = LogEntry {
            time: "12:34:56".to_owned(),
            level: LogLevel::Error,
            source: "UPDATE".to_owned(),
            message: "连接失败".to_owned(),
        };

        assert_eq!(entry.plain_text(), "[12:34:56] [ERROR] [UPDATE] 连接失败");
    }

    #[test]
    fn timestamps_are_valid_twenty_four_hour_times() {
        let stamp = stamp(0);
        let parts: Vec<_> = stamp.split(':').collect();
        assert_eq!(parts.len(), 3);
        assert!(parts[0].parse::<u8>().unwrap() < 24);
        assert!(parts[1].parse::<u8>().unwrap() < 60);
        assert!(parts[2].parse::<u8>().unwrap() < 60);
        assert_eq!(stamp.len(), 8);
    }
}
