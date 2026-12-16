use std::path::{Path, PathBuf};

pub const DEFAULT_LEVEL: &str = "info";
pub const LOG_FILE: &str = "ngrind_rCURRENT.log";
pub const RETENTION_WINDOW: u64 = 1 << 20;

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
        if let Ok(meta) = std::fs::metadata(dir) {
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

struct Scrubbed;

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
pub fn init_with(dir: &Path, level: Level, keep: u32) -> (PathBuf, flexi_logger::LoggerHandle) {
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

fn rotation_bytes(dir: &Path) -> u64 {
    let block = block_size(dir).max(1);
    let blocks = (MEASURED_BYTES_PER_RUN / block).max(1);
    blocks * block
}

fn keep_files(dir: &Path) -> u32 {
    let rotation = rotation_bytes(dir).max(1);
    ((RETENTION_WINDOW / rotation).max(1)) as u32
}

pub fn default_keep() -> u32 {
    keep_files(&default_log_dir().unwrap_or_else(|| std::env::temp_dir()))
}

const MEASURED_BYTES_PER_RUN: u64 = 690;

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
    }

    #[test]
    fn the_shipped_rotation_figures_stay_inside_the_measured_spread() {
        let dir = std::env::temp_dir().join(format!("ngrind-drift-{}", std::process::id()));
        let (path, keep) = init_with(&dir, Level::Info, 0);
        let mut samples = Vec::new();
        for _ in 0..3 {
            let before = std::fs::read_to_string(&path).map(|t| t.len()).unwrap_or(0);
            for line in startup_lines() {
                log::info!("{line}");
            }
            let after = wait_for_log(&path).len();
            samples.push((after - before) as u64);
        }
        log::info!("mining with nsec {}", crate::keys::nsec(&[0x11; 32]));
        log::error!("boom with seed {}", crate::keys::hex(&[0x11; 32]));
        let text = wait_for_log(&path);
        keep.flush();
        let _ = std::fs::remove_dir_all(&dir);
        let mean = samples.iter().sum::<u64>() as f64 / samples.len() as f64;
        let spread = samples
            .iter()
            .map(|s| (*s as f64 - mean).abs())
            .fold(0.0f64, f64::max);
        let drift = (MEASURED_BYTES_PER_RUN as f64 - mean).abs();
        assert!(
            drift <= spread.max(1.0) * 2.0,
            "shipped {MEASURED_BYTES_PER_RUN} bytes, measured mean {mean:.0}, observed spread {spread:.0}"
        );
        assert!(!text.is_empty(), "nothing was written to {}", path.display());
        assert!(text.contains("ngrind::log::tests"), "{text}");
        assert!(!text.contains(&crate::keys::nsec(&[0x11; 32])), "{text}");
        assert!(!text.contains(&crate::keys::hex(&[0x11; 32])), "{text}");
    }

    fn startup_lines() -> [&'static str; 8] {
        [
            "ngrind 0.2.1 on linux, log /tmp/ngrind/log/ngrind_rCURRENT.log, level info",
            "settings: device wgpu, gpu 0, threads auto, count 1, difficulty 20, fast false",
            "settings from /tmp/ngrind/config.toml",
            "device wgpu 0 NVIDIA RTX PRO 6000 Blackwell Max-Q Workstation Edition (Vulkan)",
            "device wgpu 1 NVIDIA RTX PRO 6000 Blackwell Max-Q Workstation Edition (Vulkan)",
            "device wgpu 2 llvmpipe (LLVM 19.1.7, 256 bits) (Vulkan, software)",
            "device cpu 0 48 threads",
            "vanity search for npub1a…, 1 in 32 keys",
        ]
    }

    fn wait_for_log(path: &Path) -> String {
        for _ in 0..100 {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            if text.contains("boom with seed") || text.lines().count() > 12 {
                return text;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::read_to_string(path).unwrap_or_default()
    }
}