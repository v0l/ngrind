use std::path::{Path, PathBuf};

pub const DEFAULT_LEVEL: &str = "info";
pub const LOG_FILE: &str = "ngrind_rCURRENT.log";
pub const RETENTION_WINDOW: u64 = 1 << 20;
pub const MEASURED_CPU_RUN_BYTES: u64 = 1120;
pub const MEASURED_GPU_RUN_BYTES: u64 = 1406;
pub const MEASURED_BYTES_PER_RUN: u64 = if MEASURED_CPU_RUN_BYTES > MEASURED_GPU_RUN_BYTES {
    MEASURED_CPU_RUN_BYTES
} else {
    MEASURED_GPU_RUN_BYTES
};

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

pub fn block_size(dir: &Path) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(meta) = dir.ancestors().find_map(|d| std::fs::metadata(d).ok()) {
            let size = meta.blksize();
            if size > 0 {
                return size;
            }
        }
    }
    0
}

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

#[cfg(not(target_arch = "wasm32"))]
struct Scrubbed;

#[cfg(not(target_arch = "wasm32"))]
impl flexi_logger::filter::LogLineFilter for Scrubbed {
    fn write(
        &self,
        now: &mut flexi_logger::DeferredNow,
        record: &log::Record<'_>,
        writer: &dyn flexi_logger::filter::LogLineWriter,
    ) -> std::io::Result<()> {
        let cleaned = scrub(&record.args().to_string());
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
pub fn init(dir: &Path, level: Level, keep: u32) -> Result<PathBuf, String> {
    let (path, handle) = build(dir, level, keep)?;
    std::mem::forget(handle);
    Ok(path)
}

#[cfg(not(target_arch = "wasm32"))]
pub struct KeptLogger(std::mem::ManuallyDrop<flexi_logger::LoggerHandle>);

#[cfg(not(target_arch = "wasm32"))]
impl KeptLogger {
    pub fn flush(&self) {
        self.0.flush();
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn init_with(dir: &Path, level: Level, keep: u32) -> (PathBuf, KeptLogger) {
    let (path, handle) = init_handle(dir, level, keep);
    (path, KeptLogger(std::mem::ManuallyDrop::new(handle)))
}

#[cfg(not(target_arch = "wasm32"))]
fn init_handle(dir: &Path, level: Level, keep: u32) -> (PathBuf, flexi_logger::LoggerHandle) {
    match build(dir, level, keep) {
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
fn build(dir: &Path, level: Level, keep: u32) -> Result<(PathBuf, flexi_logger::LoggerHandle), String> {
    use flexi_logger::{Cleanup, Criterion, Duplicate, FileSpec, Logger, Naming, WriteMode};
    std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let chosen = env_level().unwrap_or(level);
    let rotation = rotation_bytes(dir);
    let keep = if keep == 0 { keep_files(dir) } else { keep };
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
            Criterion::Size(rotation),
            Naming::Timestamps,
            Cleanup::KeepLogFiles(keep as usize),
        )
        .duplicate_to_stderr(Duplicate::Warn)
        .cleanup_in_background_thread(true)
        .start()
        .map_err(|e| format!("starting the log: {e}"))?;
    install_hook();
    Ok((dir.join(LOG_FILE), handle))
}

#[cfg(target_arch = "wasm32")]
pub fn init(dir: &Path, level: Level, keep: u32) -> Result<PathBuf, String> {
    let _ = (dir, level, keep);
    install_hook();
    Err("this build has no log file".to_string())
}

pub fn rotation_bytes(dir: &Path) -> u64 {
    let block = block_size(dir).max(1);
    MEASURED_BYTES_PER_RUN.div_ceil(block).max(1) * block
}

fn keep_files(dir: &Path) -> u32 {
    let rotation = rotation_bytes(dir).max(1);
    ((RETENTION_WINDOW / rotation).max(1)) as u32
}

pub fn default_keep() -> u32 {
    keep_files(&default_log_dir().unwrap_or_else(std::env::temp_dir))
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
    fn a_word_that_only_looks_like_a_key_survives() {
        assert_eq!(scrub("nsec1 is a bech32 prefix"), "nsec1 is a bech32 prefix");
        assert_eq!(scrub("the public published list"), "the public published list");
        assert_eq!(scrub("a hash 0123456789abcde"), "a hash 0123456789abcde");
    }

    #[test]
    fn the_rotation_size_is_the_measured_burst_rounded_to_blocks() {
        let dir = std::env::temp_dir();
        let rotation = rotation_bytes(&dir);
        let block = block_size(&dir).max(1);
        assert_eq!(rotation % block, 0, "{rotation} is not a multiple of {block}");
        assert!(rotation >= MEASURED_BYTES_PER_RUN, "{rotation} < {MEASURED_BYTES_PER_RUN}");
        assert!(rotation < MEASURED_BYTES_PER_RUN + block, "{rotation} is more than one block over");
    }

    #[test]
    fn a_log_dir_not_made_yet_reads_the_block_size_of_its_parent() {
        let parent = std::env::temp_dir();
        let missing = parent.join(format!("ngrind-missing-{}", std::process::id())).join("log");
        assert!(!missing.exists());
        assert_eq!(block_size(&missing), block_size(&parent));
        assert_eq!(rotation_bytes(&missing), rotation_bytes(&parent));
    }

    #[test]
    fn a_key_logged_through_the_file_is_scrubbed() {
        let dir = std::env::temp_dir().join(format!("ngrind-canary-{}", std::process::id()));
        let (path, _) = init_with(&dir, Level::Info, 0);
        log::info!("mining with nsec {}", crate::keys::nsec(&[0x11; 32]));
        log::error!("boom with seed {}", crate::keys::hex(&[0x11; 32]));
        let text = wait_for_log(&path);
        let _ = std::fs::remove_file(&path);
        assert!(!text.is_empty(), "nothing was written to {}", path.display());
        assert!(text.contains("ngrind::log::tests"), "{text}");
        assert!(!text.contains(&crate::keys::nsec(&[0x11; 32])), "{text}");
        assert!(!text.contains(&crate::keys::hex(&[0x11; 32])), "{text}");
    }

    fn wait_for_log(path: &Path) -> String {
        for _ in 0..100 {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            if text.contains("boom with seed") {
                return text;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::read_to_string(path).unwrap_or_default()
    }
}