//! Small local file logger for startup, lifecycle, and panic diagnostics.
//!
//! The log lives under the app data directory. It rotates by size so a long
//! running instance cannot fill the disk. Messages must never contain pairing
//! codes, connection tokens, key presses, or notification text.

use crate::config;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

const LOG_DIRECTORY: &str = "logs";
const LOG_FILE_NAME: &str = "7paws.log";
const MAX_LOG_BYTES: u64 = 1024 * 1024;
const ARCHIVED_LOGS: u32 = 3;
const MAX_MESSAGE_CHARS: usize = 4096;

struct Sink {
    path: PathBuf,
    file: Option<File>,
    bytes: u64,
    max_bytes: u64,
}

static LOGGER: OnceLock<Mutex<Sink>> = OnceLock::new();
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static PANIC_HOOK: OnceLock<()> = OnceLock::new();

/// Create the log file and install the global logger. Safe to call repeatedly.
pub fn init() -> Option<PathBuf> {
    if let Some(path) = LOG_PATH.get() {
        return Some(path.clone());
    }
    let path = config::app_data_dir()
        .join(LOG_DIRECTORY)
        .join(LOG_FILE_NAME);
    let parent = path.parent()?;
    fs::create_dir_all(parent).ok()?;
    let mut sink = Sink::open(path.clone(), MAX_LOG_BYTES).ok()?;
    if sink.bytes >= sink.max_bytes {
        let _ = sink.rotate();
    }
    if LOGGER.set(Mutex::new(sink)).is_err() {
        return None;
    }
    let _ = LOG_PATH.set(path.clone());
    Some(path)
}

/// Path of the current log file, if logging has been initialized.
pub fn path() -> Option<&'static Path> {
    LOG_PATH.get().map(PathBuf::as_path)
}

pub fn info(message: impl AsRef<str>) {
    write("INFO", message.as_ref());
}

pub fn warn(message: impl AsRef<str>) {
    write("WARN", message.as_ref());
}

pub fn error(message: impl AsRef<str>) {
    write("ERROR", message.as_ref());
}

/// Record panics before Rust aborts/unwinds, then defer to the previous hook.
pub fn install_panic_hook() {
    PANIC_HOOK.get_or_init(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let thread = std::thread::current();
            let thread = thread.name().unwrap_or("unnamed");
            let message = if let Some(value) = info.payload().downcast_ref::<&str>() {
                (*value).to_owned()
            } else if let Some(value) = info.payload().downcast_ref::<String>() {
                value.clone()
            } else {
                "non-string panic payload".to_owned()
            };
            let location = info
                .location()
                .map(|location| {
                    format!(
                        "{}:{}:{}",
                        location.file(),
                        location.line(),
                        location.column()
                    )
                })
                .unwrap_or_else(|| "unknown".to_owned());
            write(
                "PANIC",
                &format!("thread={thread} at {location}: {message}"),
            );
            previous(info);
        }));
    });
}

fn write(level: &str, message: &str) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let line = format!(
        "{} {level:<5} {}\n",
        timestamp_now(),
        clean_message(message)
    );
    let mut sink = match logger.lock() {
        Ok(sink) => sink,
        Err(poisoned) => poisoned.into_inner(),
    };
    let _ = sink.append(line.as_bytes());
}

fn clean_message(message: &str) -> String {
    let mut value = String::new();
    for ch in message.chars().take(MAX_MESSAGE_CHARS) {
        value.push(match ch {
            '\r' | '\n' | '\t' => ' ',
            other => other,
        });
    }
    if value.is_empty() {
        value.push('-');
    }
    value
}

impl Sink {
    fn open(path: PathBuf, max_bytes: u64) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let bytes = file.metadata()?.len();
        Ok(Self {
            path,
            file: Some(file),
            bytes,
            max_bytes,
        })
    }

    fn append(&mut self, line: &[u8]) -> io::Result<()> {
        if self.bytes > 0 && self.bytes.saturating_add(line.len() as u64) > self.max_bytes {
            self.rotate()?;
        }
        let Some(file) = self.file.as_mut() else {
            return Err(io::Error::other("log file is closed"));
        };
        file.write_all(line)?;
        self.bytes = self.bytes.saturating_add(line.len() as u64);
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        let oldest = archive_path(&self.path, ARCHIVED_LOGS);
        match fs::remove_file(&oldest) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        for index in (1..ARCHIVED_LOGS).rev() {
            let from = archive_path(&self.path, index);
            if from.exists() {
                fs::rename(&from, archive_path(&self.path, index + 1))?;
            }
        }
        if self.path.exists() {
            fs::rename(&self.path, archive_path(&self.path, 1))?;
        }
        self.file = Some(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?,
        );
        self.bytes = 0;
        Ok(())
    }
}

fn archive_path(path: &Path, index: u32) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{index}"));
    PathBuf::from(name)
}

fn timestamp_now() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);
    format_unix_millis(millis)
}

fn format_unix_millis(millis: i64) -> String {
    let seconds = millis.div_euclid(1000);
    let millis_part = millis.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis_part:03}Z",
        seconds_of_day / 3600,
        (seconds_of_day % 3600) / 60,
        seconds_of_day % 60
    )
}

// Howard Hinnant's civil_from_days algorithm, with 1970-01-01 as day 0.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += if month <= 2 { 1 } else { 0 };
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_timestamp_is_stable() {
        assert_eq!(format_unix_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_unix_millis(1_700_000_000_123),
            "2023-11-14T22:13:20.123Z"
        );
    }

    #[test]
    fn multiline_messages_stay_on_one_log_line() {
        assert_eq!(
            clean_message("first\nsecond\r\nthird"),
            "first second  third"
        );
        assert_eq!(clean_message(""), "-");
    }

    #[test]
    fn log_rotates_by_size() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir()
            .join(format!("7paws-log-test-{unique}"))
            .join("7paws.log");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut sink = Sink::open(path.clone(), 20).unwrap();
        sink.append(b"0123456789\n").unwrap();
        sink.append(b"abcdefghij\n").unwrap();
        sink.append(b"ABCDEFGHIJ\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "ABCDEFGHIJ\n");
        assert_eq!(
            fs::read_to_string(archive_path(&path, 1)).unwrap(),
            "abcdefghij\n"
        );
        assert_eq!(
            fs::read_to_string(archive_path(&path, 2)).unwrap(),
            "0123456789\n"
        );
    }
}
