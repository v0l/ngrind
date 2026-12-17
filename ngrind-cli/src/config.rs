use ngrind::log::Level;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    device: Option<String>,
    gpu: Option<u32>,
    threads: Option<usize>,
    count: Option<usize>,
    difficulty: Option<u32>,
    fast: Option<bool>,
    log_level: Option<String>,
    log_dir: Option<PathBuf>,
    log_keep: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub device: Device,
    pub gpu: u32,
    pub threads: Option<usize>,
    pub count: usize,
    pub difficulty: u32,
    pub fast: bool,
    pub log_level: Level,
    pub log_dir: Option<PathBuf>,
    pub log_keep: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Device {
    #[default]
    Auto,
    Cuda,
    Wgpu,
    Cpu,
}

impl Device {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Device::Auto),
            "cuda" | "nv" => Ok(Device::Cuda),
            "wgpu" | "gpu" => Ok(Device::Wgpu),
            "cpu" => Ok(Device::Cpu),
            other => Err(format!(
                "unknown device {other:?}, use one of auto, cuda, wgpu, cpu"
            )),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Device::Auto => "auto",
            Device::Cuda => "cuda",
            Device::Wgpu => "wgpu",
            Device::Cpu => "cpu",
        }
    }
}

impl std::fmt::Display for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl std::str::FromStr for Device {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Device::parse(text)
    }
}

impl Config {
    pub fn default_log_dir() -> PathBuf {
        ngrind::log::default_log_dir().unwrap_or_else(|| PathBuf::from("ngrind-log"))
    }

    pub fn log_dir(&self) -> PathBuf {
        self.log_dir.clone().unwrap_or_else(Config::default_log_dir)
    }

    pub fn level(&self) -> Level {
        ngrind::log::env_level().unwrap_or(self.log_level)
    }

    pub fn keep(&self) -> u32 {
        std::env::var("NGRIND_LOG_KEEP")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(self.log_keep)
    }

    pub fn to_text(&self) -> String {
        let threads = self.threads.map(|t| t.to_string()).unwrap_or_default();
        let dir = self
            .log_dir
            .as_ref()
            .map(|d| format!("\"{}\"", d.display()))
            .unwrap_or_default();
        format!(
            "device = \"{}\"\ngpu = {}\nthreads = {threads}\ncount = {}\ndifficulty = {}\nfast = {}\nlog_level = \"{}\"\nlog_dir = {dir}\nlog_keep = {}\n",
            self.device.label(),
            self.gpu,
            self.count,
            self.difficulty,
            self.fast,
            self.log_level.label(),
            self.log_keep
        )
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            device: Device::Auto,
            gpu: 0,
            threads: None,
            count: 1,
            difficulty: 20,
            fast: false,
            log_level: Level::Info,
            log_dir: None,
            log_keep: ngrind::log::default_keep(),
        }
    }
}

pub fn config_path(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = override_path {
        return Some(path.to_path_buf());
    }
    if let Ok(from_env) = std::env::var("NGRIND_CONFIG")
        && !from_env.trim().is_empty()
    {
        return Some(PathBuf::from(from_env));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("ngrind").join("config.toml"))
}

pub fn load(path: Option<&Path>) -> Result<(Config, Option<PathBuf>, Vec<String>), String> {
    let found = config_path(path);
    let Some(found) = found else {
        return Ok((Config::default(), None, Vec::new()));
    };
    if !found.exists() {
        return Ok((Config::default(), None, Vec::new()));
    }
    let text = std::fs::read_to_string(&found)
        .map_err(|e| format!("reading {}: {e}", found.display()))?;
    let raw: Raw = toml::from_str(&text).map_err(|e| format!("{}: {e}", found.display()))?;
    let default = Config::default();
    let config = Config {
        device: raw
            .device
            .as_deref()
            .map(Device::parse)
            .transpose()
            .map_err(|e| format!("{}: device: {e}", found.display()))?
            .unwrap_or(default.device),
        gpu: raw.gpu.unwrap_or(default.gpu),
        threads: raw.threads.or(default.threads),
        count: raw.count.unwrap_or(default.count),
        difficulty: raw.difficulty.unwrap_or(default.difficulty),
        fast: raw.fast.unwrap_or(default.fast),
        log_level: raw
            .log_level
            .as_deref()
            .map(Level::parse)
            .transpose()
            .map_err(|e| format!("{}: log_level: {e}", found.display()))?
            .unwrap_or(default.log_level),
        log_dir: raw.log_dir.or(default.log_dir),
        log_keep: raw.log_keep.unwrap_or(default.log_keep),
    };
    Ok((config, Some(found), Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_key_is_an_error_and_is_named() {
        let dir = std::env::temp_dir().join(format!("ngrind-config-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "device = \"cpu\"\ncount = 2\nnseck = \"nsec1abc\"\n").unwrap();
        let error = load(Some(&path)).unwrap_err();
        assert!(error.contains("nseck"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_with_the_wrong_type_is_an_error() {
        let dir = std::env::temp_dir().join(format!("ngrind-config-type-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "count = \"many\"\n").unwrap();
        assert!(load(Some(&path)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_known_file_sets_the_settings() {
        let dir = std::env::temp_dir().join(format!("ngrind-config-test2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            "device = \"wgpu\"\ngpu = 1\ncount = 3\nlog_level = \"debug\"\nlog_dir = \"/tmp/ngrind-log\"\n",
        )
        .unwrap();
        let (config, found, unknown) = load(Some(&path)).unwrap();
        assert_eq!(found.as_deref(), Some(path.as_path()));
        assert!(unknown.is_empty());
        assert_eq!(config.device, Device::Wgpu);
        assert_eq!(config.gpu, 1);
        assert_eq!(config.count, 3);
        assert_eq!(config.log_level, Level::Debug);
        assert_eq!(config.log_dir().display().to_string(), "/tmp/ngrind-log");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let dir = std::env::temp_dir().join(format!("ngrind-config-test3-{}", std::process::id()));
        let path = dir.join("nope.toml");
        std::fs::create_dir_all(&dir).unwrap();
        let (config, found, unknown) = load(Some(&path)).unwrap();
        assert!(found.is_none());
        assert!(unknown.is_empty());
        assert_eq!(config, Config::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_the_command_writes_the_file_reads_back() {
        let dir = std::env::temp_dir().join(format!("ngrind-config-test4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let written = Config {
            device: Device::Wgpu,
            gpu: 2,
            threads: Some(8),
            count: 4,
            difficulty: 22,
            fast: true,
            log_level: Level::Trace,
            log_dir: Some(PathBuf::from("/tmp/ngrind-log")),
            log_keep: 5,
        };
        std::fs::write(&path, written.to_text()).unwrap();
        let (read_back, _, _) = load(Some(&path)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(read_back, written);
    }

    #[test]
    fn device_parses_what_it_writes() {
        for device in [Device::Auto, Device::Cuda, Device::Wgpu, Device::Cpu] {
            assert_eq!(Device::parse(device.label()).unwrap(), device);
        }
        assert!(Device::parse("metal").is_err());
    }
}