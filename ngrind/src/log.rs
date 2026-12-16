use std::path::{Path, PathBuf};

pub const DEFAULT_LEVEL: &str = "info";
pub const LOG_FILE: &str = "ngrind_rCURRENT.log";
pub const KEEP_FILES: usize = 3;
pub const ROTATION_BYTES: u64 = 4 << 20;

pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let word = word_at(text, i);
        if !word.is_empty() {
            if let Some(body) = key_body(word) {
                out.push_str(&word[..word.len() - body.len()]);
                i += word.len();
                continue;
            }
            if word.len() == KEY_HEX && word.bytes().all(|b| b.is_ascii_hexdigit()) {
                out.push_str("<hex>");
                i += word.len();
                continue;
            }
        }
        let c = text[i..].chars().next().expect("a char boundary");
        out.push(c);
        i += c.len_utf8();
    }
    out
}

const KEY_HEX: usize = 64;
const KEY_BECH32_BODY: usize = 58;

fn key_body(word: &str) -> Option<&str> {
    let (hrp, body) = word.split_once('1')?;
    if hrp != "nsec" || body.len() != KEY_BECH32_BODY {
        return None;
    }
    bech32::decode(word).ok().map(|_| body)
}

fn word_at(text: &str, start: usize) -> &str {
    let before = start == 0 || !text.as_bytes()[start - 1].is_ascii_alphanumeric();
    if !before {
        return "";
    }
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    &rest[..end]
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Level {
    Off,
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

impl Level {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "quiet" => Ok(Level::Off),
            "error" => Ok(Level::Error),
            "warn" | "warning" => Ok(Level::Warn),
            "info" => Ok(Level::Info),
            "debug" => Ok(Level::Debug),
            "trace" => Ok(Level::Trace),
            other => Err(format!(
                "unknown log level {other:?}, use one of off, error, warn, info, debug, trace"
            )),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Trace => "trace",
        }
    }
}

impl std::fmt::Display for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl std::str::FromStr for Level {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Level::parse(text)
    }
}

pub fn data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("ngrind"))
}

pub fn default_log_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("log"))
}

pub fn env_level() -> Option<Level> {
    std::env::var("NGRIND_LOG")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .and_then(|v| Level::parse(&v).ok())
}

struct Scrubbed;

impl flexi_logger::filter::LogLineFilter for Scrubbed {
    fn write(
        &self,
        now: &mut flexi_logger::DeferredNow,
        record: &log::Record<'_>,
        writer: &dyn flexi_logger::filter::LogLineWriter,
    ) -> std::io::Result<()> {
        let cleaned = record.args().to_string();
        let cleaned = scrub(&cleaned);
        let args = format_args!("{cleaned}");
        let rebuilt = log::Record::builder()
            .args(args)
            .level(record.level())
            .target(record.target())
            .file(record.file())
            .line(record.line())
            .module_path(record.module_path())
            .build();
        writer.write(now, &rebuilt)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn init(dir: &Path, level: Level) -> Result<PathBuf, String> {
    let (path, handle) = build(dir, level)?;
    std::mem::forget(handle);
    Ok(path)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn init_with(dir: &Path, level: Level) -> (PathBuf, flexi_logger::LoggerHandle) {
    match build(dir, level) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("ngrind: no log file, {e}");
            let handle = flexi_logger::Logger::try_with_str("off")
                .expect("off is a valid specification")
                .log_to_stderr()
                .start()
                .expect("a stderr logger starts");
            (PathBuf::new(), handle)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn build(dir: &Path, level: Level) -> Result<(PathBuf, flexi_logger::LoggerHandle), String> {
    use flexi_logger::{Cleanup, Criterion, Duplicate, FileSpec, Logger, Naming, WriteMode};
    std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let chosen = env_level().unwrap_or(level);
    let spec = FileSpec::default()
        .directory(dir)
        .basename("ngrind")
        .suppress_timestamp();
    let handle = Logger::try_with_str(chosen.label())
        .map_err(|e| format!("bad log specification: {e}"))?
        .log_to_file(spec)
        .filter(Box::new(Scrubbed))
        .write_mode(WriteMode::Async)
        .append()
        .rotate(
            Criterion::Size(ROTATION_BYTES),
            Naming::Timestamps,
            Cleanup::KeepLogFiles(KEEP_FILES),
        )
        .duplicate_to_stderr(Duplicate::Warn)
        .cleanup_in_background_thread(true)
        .start()
        .map_err(|e| format!("starting the log: {e}"))?;
    install_hook();
    Ok((dir.join(LOG_FILE), handle))
}

#[cfg(target_arch = "wasm32")]
pub fn init(dir: &Path, level: Level) -> Result<PathBuf, String> {
    let _ = (dir, level);
    install_hook();
    Err("this build has no log file".to_string())
}

fn install_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "no message".to_string()
        };
        log::error!("panic at {location}: {payload}");
        let backtrace = std::backtrace::Backtrace::force_capture();
        log::error!("backtrace:\n{backtrace}");
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_level() {
        assert_eq!(Level::parse("TRACE").unwrap(), Level::Trace);
        assert_eq!(Level::parse(" warn ").unwrap(), Level::Warn);
        assert_eq!(Level::parse("off").unwrap(), Level::Off);
        assert!(Level::parse("loud").is_err());
        assert_eq!(Level::default(), Level::Info);
    }

    #[test]
    fn a_mined_key_and_seed_never_reach_the_log() {
        let secret = [0xab; 32];
        let public = [0xcd; 32];
        let npub = crate::keys::npub(&public);
        let nsec = crate::keys::nsec(&secret);
        let hex = crate::keys::hex(&secret);
        let cleaned = scrub(&format!("found {npub} seed {hex} nsec {nsec}"));
        assert!(!cleaned.contains(&nsec), "{cleaned}");
        assert!(!cleaned.contains(&hex), "{cleaned}");
        assert!(cleaned.contains(&npub), "{cleaned}");
    }

    #[test]
    fn a_key_inside_a_json_line_is_scrubbed() {
        let secret = [7u8; 32];
        let cleaned = scrub(&format!("{{\"nsec\":\"{}\"}}", crate::keys::nsec(&secret)));
        assert_eq!(cleaned, "{\"nsec\":\"nsec1\"}");
    }

    #[test]
    fn the_rotation_size_is_a_set_log_size() {
        assert!(ROTATION_BYTES >= flexi_logger::DEFAULT_BUFFER_CAPACITY as u64);
        assert!(ROTATION_BYTES.is_power_of_two());
    }

    #[test]
    fn a_word_that_only_looks_like_a_key_survives() {
        assert_eq!(scrub("nsec1 is a bech32 prefix"), "nsec1 is a bech32 prefix");
        assert_eq!(scrub("the public published list"), "the public published list");
        assert_eq!(scrub("a hash 0123456789abcde"), "a hash 0123456789abcde");
    }

    fn wait_for_log(path: &std::path::Path) -> String {
        for _ in 0..100 {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            if text.contains("boom with seed") {
                return text;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn a_log_file_holds_no_mined_key() {
        let secret = [0x11; 32];
        let dir = std::env::temp_dir().join(format!("ngrind-log-test-{}", std::process::id()));
        let (path, keep) = init_with(&dir, Level::Info);
        log::info!("mining with nsec {}", crate::keys::nsec(&secret));
        log::error!("boom with seed {}", crate::keys::hex(&secret));
        let text = wait_for_log(&path);
        keep.flush();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!text.is_empty(), "nothing was written to {}", path.display());
        assert!(!text.contains(&crate::keys::nsec(&secret)), "{text}");
        assert!(!text.contains(&crate::keys::hex(&secret)), "{text}");
        assert!(text.contains("ngrind::log::tests"), "{text}");
    }
}