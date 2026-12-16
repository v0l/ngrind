mod config;

use anyhow::{Context, Result, bail};
use clap::{ArgAction, Parser, Subcommand, ValueEnum};
use config::{Config, Device};
use ngrind::event::{PowFound, Template, parse_tags};
use ngrind::log::Level;
use ngrind::{Alphabet, Control, Pattern, Phase, cpu, keys};
use secp256k1::{Keypair, SecretKey};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(
    name = "ngrind",
    version,
    about = "Mine vanity npubs and NIP-13 proof of work events"
)]
struct Cli {
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    #[arg(long, global = true, value_name = "LEVEL", value_enum)]
    log_level: Option<LevelArg>,

    #[arg(long, global = true, value_name = "DIR")]
    log_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, ValueEnum)]
enum LevelArg {
    Off,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LevelArg {
    fn level(self) -> Level {
        match self {
            LevelArg::Off => Level::Off,
            LevelArg::Error => Level::Error,
            LevelArg::Warn => Level::Warn,
            LevelArg::Info => Level::Info,
            LevelArg::Debug => Level::Debug,
            LevelArg::Trace => Level::Trace,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    Vanity(VanityArgs),
    Pow(PowArgs),
    Devices(DevicesArgs),
    Check(CheckArgs),
    Config(ConfigArgs),
    Log(LogArgs),
}

#[derive(Parser)]
struct ConfigArgs {
    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
struct DevicesArgs {
    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
struct CheckArgs {
    #[command(flatten)]
    common: Common,

    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
struct LogArgs {
    #[command(subcommand)]
    action: LogAction,
}

#[derive(Subcommand)]
enum LogAction {
    Path,
    Tail {
        #[arg(long, default_value_t = 40)]
        lines: usize,
    },
    Export {
        #[arg(long, value_name = "PATH")]
        to: Option<PathBuf>,
    },
    Level,
}

#[derive(Parser)]
struct Common {
    #[arg(long, value_enum, value_name = "DEVICE")]
    device: Option<DeviceArg>,

    #[arg(long)]
    gpu: Option<u32>,

    #[arg(long)]
    threads: Option<usize>,

    #[arg(long)]
    count: Option<usize>,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum DeviceArg {
    Auto,
    Cuda,
    Wgpu,
    Cpu,
}

impl DeviceArg {
    fn device(self) -> Device {
        match self {
            DeviceArg::Auto => Device::Auto,
            DeviceArg::Cuda => Device::Cuda,
            DeviceArg::Wgpu => Device::Wgpu,
            DeviceArg::Cpu => Device::Cpu,
        }
    }
}

#[derive(Parser)]
struct VanityArgs {
    #[command(flatten)]
    common: Common,

    #[arg(long)]
    prefix: Option<String>,

    #[arg(long)]
    suffix: Option<String>,

    #[arg(long)]
    hex: bool,

    #[arg(long)]
    checkpoint: Option<PathBuf>,
}

#[derive(Parser)]
struct PowArgs {
    #[command(flatten)]
    common: Common,

    #[arg(long)]
    file: Option<PathBuf>,

    #[arg(long)]
    event: Option<String>,

    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=256))]
    difficulty: Option<u32>,

    /// Secret key as nsec or 64 digit hex. Visible to every process on the
    /// machine (ps, /proc/<pid>/cmdline) and to the shell history; prefer
    /// --nsec-stdin or --nsec-file.
    #[arg(long)]
    nsec: Option<String>,

    /// Read the secret key from the first line of standard input.
    #[arg(long, conflicts_with_all = ["nsec", "nsec_file"], action = ArgAction::SetTrue)]
    nsec_stdin: bool,

    /// Read the secret key from the first line of a file.
    #[arg(long, conflicts_with_all = ["nsec", "nsec_stdin"])]
    nsec_file: Option<PathBuf>,

    #[arg(long, action = ArgAction::SetTrue)]
    fast: bool,
}

struct Progress {
    done: AtomicU64,
    stop: Arc<AtomicBool>,
    unit: &'static str,
    started: Mutex<Option<Instant>>,
}

impl Control for Progress {
    fn add(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn phase(&self, phase: Phase) {
        if phase == Phase::Search {
            self.started
                .lock()
                .expect("no panic holds this lock")
                .get_or_insert_with(Instant::now);
        }
    }

    fn log(&self, text: &str) {
        log::info!("{text}");
    }
}

fn report(progress: &Arc<Progress>, expected: f64) -> std::thread::JoinHandle<()> {
    let progress = progress.clone();
    std::thread::spawn(move || {
        let mut last = (Instant::now(), 0u64);
        while !progress.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            if last.0.elapsed() < Duration::from_secs(5) {
                continue;
            }
            let done = progress.done.load(Ordering::Relaxed);
            let rate = (done - last.1) as f64 / last.0.elapsed().as_secs_f64();
            let chance = if expected > 0.0 {
                -(-(done as f64) / expected).exp_m1() * 100.0
            } else {
                0.0
            };
            eprintln!(
                "{} {}, {}/s, {chance:.1} % chance by now",
                count(done as f64),
                progress.unit,
                count(rate)
            );
            last = (Instant::now(), done);
        }
    })
}

fn count(v: f64) -> String {
    let units = ["", "k", "M", "G", "T", "P"];
    let (mut x, mut i) = (v, 0);
    while x >= 1000.0 && i + 1 < units.len() {
        x /= 1000.0;
        i += 1;
    }
    format!("{x:.2} {}", units[i]).trim_end().to_string()
}

fn setup(unit: &'static str) -> Result<Arc<Progress>> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::SeqCst))?;
    Ok(Arc::new(Progress {
        done: AtomicU64::new(0),
        stop,
        unit,
        started: Mutex::new(None),
    }))
}

fn finish(progress: &Progress, matched: usize) {
    let elapsed = progress
        .started
        .lock()
        .expect("no panic holds this lock")
        .map(|s| s.elapsed().as_secs_f64());
    let done = progress.done.load(Ordering::Relaxed);
    eprintln!(
        "{matched} found after {} {}",
        count(done as f64),
        progress.unit
    );
    if let Some(t) = elapsed.filter(|t| *t > 0.0) {
        eprintln!("{:.1} s, {}/s on average", t, count(done as f64 / t));
    }
    if let Some(t) = elapsed.filter(|t| *t > 0.0) {
        log::info!(
            "{} found {} {} in {:.1} s at {}/s",
            matched,
            count(done as f64),
            progress.unit,
            t,
            count(done as f64 / t)
        );
    }
}

struct Settings {
    config: Config,
    found_file: Option<PathBuf>,
    warnings: Vec<String>,
}

impl Settings {
    fn config_file_label(&self) -> String {
        self.found_file
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "the default one".to_string())
    }
}

fn settings(cli: &Cli) -> Result<Settings> {
    let (mut config, found_file, warnings) = config::load(cli.config.as_deref())
        .map_err(anyhow::Error::msg)
        .with_context(|| "the config file could not be read")?;
    let common = cli.common();
    if let Some(device) = common.device {
        config.device = device.device();
    }
    if let Some(gpu) = common.gpu {
        config.gpu = gpu;
    }
    if let Some(threads) = common.threads {
        config.threads = Some(threads);
    }
    if let Some(count) = common.count {
        config.count = count;
    }
    if let Some(level) = &cli.log_level {
        config.log_level = level.clone().level();
    }
    if let Some(dir) = &cli.log_dir {
        config.log_dir = Some(dir.clone());
    }
    if config.count < 1 {
        bail!(
            "count must be at least 1, the setting in use is {}",
            config.count
        );
    }
    Ok(Settings {
        config,
        found_file,
        warnings,
    })
}

impl Cli {
    fn common(&self) -> &Common {
        match &self.command {
            Command::Vanity(args) => &args.common,
            Command::Pow(args) => &args.common,
            Command::Check(args) => &args.common,
            _ => &Common {
                device: None,
                gpu: None,
                threads: None,
                count: None,
            },
        }
    }
}

fn vanity(args: VanityArgs, settings: &Settings) -> Result<()> {
    let alphabet = if args.hex {
        Alphabet::Hex
    } else {
        Alphabet::Npub
    };
    let pattern = Pattern::parse(
        alphabet,
        args.prefix.as_deref().unwrap_or_default(),
        args.suffix.as_deref().unwrap_or_default(),
    )
    .map_err(anyhow::Error::msg)?;
    eprintln!(
        "searching for {}, 1 in {} keys",
        pattern.describe(),
        count(pattern.expected())
    );
    log::info!(
        "vanity search for {}, 1 in {} keys",
        pattern.describe(),
        pattern.expected() as u64
    );
    let progress = setup("keys")?;
    let reporter = report(&progress, pattern.expected());
    let hits = Mutex::new(0usize);
    let limit = settings.config.count.max(1);
    let found = |secret: [u8; 32], public: [u8; 32]| {
        let mut n = hits.lock().expect("no panic holds this lock");
        if *n >= limit {
            return;
        }
        *n += 1;
        println!("npub  {}", keys::npub(&public));
        println!("hex   {}", keys::hex(&public));
        println!("nsec  {}", keys::nsec(&secret));
        println!();
        if *n >= limit {
            progress.stop.store(true, Ordering::SeqCst);
        }
    };
    let threads = settings.config.threads.unwrap_or_else(cpu::cores);
    let result = match (&args.checkpoint, settings.config.device) {
        (Some(path), Device::Auto | Device::Cuda) => {
            sequential(&progress, &pattern, settings.config.gpu, path, &found)
        }
        (Some(_), _) => Err("--checkpoint needs the CUDA backend".to_string()),
        (None, _) => {
            let backend = choose(&settings.config)?;
            eprintln!("using {}", backend.label());
            log::info!("using {}", backend.label());
            ngrind::backend::vanity(&backend, progress.as_ref(), &pattern, threads, &found)
        }
    };
    progress.stop.store(true, Ordering::SeqCst);
    let _ = reporter.join();
    finish(&progress, *hits.lock().expect("no panic holds this lock"));
    result.map_err(anyhow::Error::msg)
}

#[cfg(feature = "cuda")]
fn sequential(
    progress: &Arc<Progress>,
    pattern: &Pattern,
    gpu: u32,
    path: &std::path::Path,
    found: ngrind::OnFound,
) -> Result<(), String> {
    log::info!("checkpoint search on gpu {gpu}, checkpoint {}", path.display());
    ngrind::cuda::vanity_sequential(progress.as_ref(), pattern, gpu, path, found)
}

#[cfg(not(feature = "cuda"))]
fn sequential(
    _: &Arc<Progress>,
    _: &Pattern,
    _: u32,
    _: &std::path::Path,
    _: ngrind::OnFound,
) -> Result<(), String> {
    Err("this build has no CUDA support".into())
}

fn choose(config: &Config) -> Result<ngrind::backend::Backend> {
    use ngrind::backend::{Kind, available, best};
    let all = available();
    let want = match config.device {
        Device::Auto => return Ok(best(&all)),
        Device::Cuda => Kind::Cuda,
        Device::Wgpu => Kind::Wgpu,
        Device::Cpu => Kind::Cpu,
    };
    all.into_iter()
        .filter(|b| b.kind == want)
        .nth(if want == Kind::Cpu {
            0
        } else {
            config.gpu as usize
        })
        .with_context(|| {
            format!(
                "no {} device {} in this build or on this machine",
                want.label(),
                config.gpu
            )
        })
}

fn read_secret(read: &mut dyn std::io::Read) -> Result<[u8; 32]> {
    let mut text = String::new();
    read.read_to_string(&mut text)
        .context("reading the secret key")?;
    let line = text.lines().next().unwrap_or_default().trim();
    keys::parse_secret_any(line).map_err(anyhow::Error::msg)
}

fn signer_of(args: &PowArgs) -> Result<Option<Keypair>> {
    let secret = if args.nsec_stdin {
        eprintln!("waiting for the nsec on standard input (first line)");
        log::info!("waiting for the nsec on standard input");
        Some(read_secret(&mut std::io::stdin().lock())?)
    } else if let Some(path) = &args.nsec_file {
        log::info!("reading the nsec from {}", path.display());
        Some(read_secret(&mut std::fs::File::open(path).with_context(|| {
            format!("reading {}", path.display())
        })?)?)
    } else {
        if args.nsec.is_some() {
            eprintln!(
                "warning: --nsec puts the secret key on the command line, where ps, \
                 /proc/<pid>/cmdline and the shell history can read it; \
                 prefer --nsec-stdin or --nsec-file"
            );
        }
        match args.nsec.as_deref() {
            Some(text) => Some(keys::parse_secret_any(text).map_err(anyhow::Error::msg)?),
            None => None,
        }
    };
    secret
        .map(|secret| {
            Ok(Keypair::from_secret_key(&SecretKey::from_secret_bytes(
                secret,
            )?))
        })
        .transpose()
}

fn pow(args: PowArgs, settings: &Settings) -> Result<()> {
    let text = match (&args.event, &args.file) {
        (Some(json), _) => json.clone(),
        (None, Some(path)) => {
            log::info!("reading the event from {}", path.display());
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?
        }
        _ => bail!("give the event with --event or --file"),
    };
    let event: serde_json::Value = serde_json::from_str(&text).context("the event is not JSON")?;
    let signer = signer_of(&args)?;
    let pubkey = match &signer {
        Some(pair) => keys::hex(&pair.x_only_public_key().0.to_byte_array()),
        None => event["pubkey"]
            .as_str()
            .context("the event has no pubkey and no --nsec was given")?
            .to_string(),
    };
    let kind = event["kind"]
        .as_u64()
        .and_then(|k| u16::try_from(k).ok())
        .context("kind must be an integer between 0 and 65535")?;
    let content = event
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or_default()
        .to_string();
    let tags = match event.get("tags") {
        Some(tags) => parse_tags(&tags.to_string()).map_err(anyhow::Error::msg)?,
        None => Vec::new(),
    };
    let difficulty = args.difficulty.unwrap_or(settings.config.difficulty);
    let fast = args.fast || settings.config.fast;
    let template = Template {
        pubkey,
        kind,
        tags,
        content,
        difficulty,
        fast,
    };
    let expected = (difficulty as f64).exp2();
    eprintln!("difficulty {difficulty} bits, 1 in {} hashes", count(expected));
    log::info!("pow search, difficulty {difficulty} bits, 1 in {} hashes", count(expected));

    let progress = setup("hashes")?;
    let reporter = report(&progress, expected);
    let limit = settings.config.count.max(1);
    let hits: Mutex<Vec<PowFound>> = Mutex::new(Vec::new());
    let found = |f: PowFound| {
        let mut list = hits.lock().expect("no panic holds this lock");
        if list.len() >= limit {
            return;
        }
        println!("{}", f.event);
        if !f.signed {
            eprintln!(
                "unsigned: use created_at {} and the tags above, then sign it yourself",
                f.created_at
            );
        }
        list.push(f);
        if list.len() >= limit {
            progress.stop.store(true, Ordering::SeqCst);
        }
    };
    let threads = settings.config.threads.unwrap_or_else(cpu::cores);
    let backend = choose(&settings.config)?;
    eprintln!("using {}", backend.label());
    log::info!("using {}", backend.label());
    let result = ngrind::backend::pow(
        &backend,
        progress.as_ref(),
        &template,
        signer.as_ref(),
        threads,
        &found,
    );
    progress.stop.store(true, Ordering::SeqCst);
    let _ = reporter.join();
    finish(
        &progress,
        hits.lock().expect("no panic holds this lock").len(),
    );
    result.map_err(anyhow::Error::msg)
}

fn devices(json: bool) -> Result<()> {
    let all = ngrind::backend::available();
    if json {
        let rows: Vec<_> = all
            .iter()
            .map(|b| {
                serde_json::json!({
                    "kind": b.kind.label(),
                    "index": b.index,
                    "name": b.name,
                    "software": b.software,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    for b in &all {
        println!("{:<5} {}  {}", b.kind.label(), b.index, b.name);
    }
    Ok(())
}

fn check(args: CheckArgs, settings: &Settings) -> Result<()> {
    let all = ngrind::backend::available();
    let chosen = choose(&settings.config).ok();
    let wanted = match settings.config.device {
        Device::Auto => "auto".to_string(),
        other => other.label().to_string(),
    };
    if args.json {
        let chosen = chosen.as_ref().map(|b| {
            serde_json::json!({
                "kind": b.kind.label(),
                "index": b.index,
                "name": b.name,
                "software": b.software,
            })
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "wanted": wanted,
                "gpu": settings.config.gpu,
                "threads": settings.config.threads,
                "chosen": chosen,
                "devices": all.iter().map(|b| serde_json::json!({
                    "kind": b.kind.label(),
                    "index": b.index,
                    "name": b.name,
                    "software": b.software,
                })).collect::<Vec<_>>(),
            }))?
        );
        return Ok(());
    }
    println!("wanted {wanted}{}", if wanted == "auto" { String::new() } else { format!(" gpu {}", settings.config.gpu) });
    println!("threads {}", settings.config.threads.unwrap_or_else(cpu::cores));
    println!("devices");
    for b in &all {
        println!("{:<5} {}  {}", b.kind.label(), b.index, b.name);
    }
    match &chosen {
        Some(b) => println!("chosen {}", b.label()),
        None => println!("chosen none, no device matches the setting"),
    }
    Ok(())
}

fn config_command(args: ConfigArgs, settings: &Settings) -> Result<()> {
    if args.json {
        let mut map = serde_json::Map::new();
        map.insert("device".into(), serde_json::json!(settings.config.device.label()));
        map.insert("gpu".into(), serde_json::json!(settings.config.gpu));
        map.insert(
            "threads".into(),
            settings.config.threads.map_or(serde_json::Value::Null, |t| serde_json::json!(t)),
        );
        map.insert("count".into(), serde_json::json!(settings.config.count));
        map.insert("difficulty".into(), serde_json::json!(settings.config.difficulty));
        map.insert("fast".into(), serde_json::json!(settings.config.fast));
        map.insert("log_level".into(), serde_json::json!(settings.config.level().label()));
        map.insert("log_dir".into(), serde_json::json!(settings.config.log_dir().display().to_string()));
        map.insert("log_keep".into(), serde_json::json!(settings.config.keep()));
        map.insert(
            "config_file".into(),
            serde_json::json!(settings.found_file.as_ref().map(|p| p.display().to_string())),
        );
        println!("{}", serde_json::to_string_pretty(&map)?);
        return Ok(());
    }
    print!("{}", settings.config.to_text());
    println!("# from {}", settings.config_file_label());
    Ok(())
}

fn log_command(action: LogAction, settings: &Settings) -> Result<()> {
    let dir = settings.config.log_dir();
    let path = dir.join(ngrind::log::LOG_FILE);
    match action {
        LogAction::Path => {
            if path.exists() {
                println!("{}", path.display());
            } else {
                println!("{} does not exist yet", path.display());
            }
        }
        LogAction::Tail { lines } => {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let shown: Vec<&str> = text.lines().rev().take(lines).collect();
            for line in shown.into_iter().rev() {
                println!("{}", ngrind::log::scrub(line));
            }
        }
        LogAction::Export { to } => {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let scrubbed: String = text.lines().map(|l| format!("{}\n", ngrind::log::scrub(l))).collect();
            match to {
                Some(target) => {
                    std::fs::write(&target, scrubbed)
                        .with_context(|| format!("writing {}", target.display()))?;
                    println!("wrote {}", target.display());
                }
                None => print!("{scrubbed}"),
            }
        }
        LogAction::Level => {
            let level = settings.config.level();
            let source = if ngrind::log::env_level().is_some() {
                "NGRIND_LOG"
            } else if settings.found_file.is_some() {
                "the config file"
            } else {
                "the default"
            };
            println!("{level} from {source}");
            println!(
                "change it with --log-level, NGRIND_LOG or log_level in {}",
                settings.config_file_label()
            );
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let settings = settings(&cli)?;
    for warning in &settings.warnings {
        eprintln!("{warning}");
    }
    let level = settings.config.level();
    let log_path = match ngrind::log::init(&settings.config.log_dir(), level, settings.config.keep()) {
        Ok(path) => path,
        Err(e) => {
            eprintln!("ngrind: no log file, {e}");
            PathBuf::new()
        }
    };
    log_startup(&settings, &log_path);
    run(cli.command, &settings)
}

fn log_startup(settings: &Settings, log_path: &std::path::Path) {
    let level = settings.config.level();
    log::info!(
        "ngrind {} on {}, log {}, level {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        if log_path.as_os_str().is_empty() {
            "none".to_string()
        } else {
            log_path.display().to_string()
        },
        level.label()
    );
    log::info!(
        "settings: device {}, gpu {}, threads {}, count {}, difficulty {}, fast {}",
        settings.config.device.label(),
        settings.config.gpu,
        settings.config.threads.map(|t| t.to_string()).unwrap_or_else(|| "auto".to_string()),
        settings.config.count,
        settings.config.difficulty,
        settings.config.fast
    );
    match &settings.found_file {
        Some(path) => log::info!("settings from {}", path.display()),
        None => log::info!("no config file, using the defaults"),
    }
    for backend in ngrind::backend::available() {
        log::info!("device {} {} {}", backend.kind.label(), backend.index, backend.name);
    }
}

fn run(command: Command, settings: &Settings) -> Result<()> {
    match command {
        Command::Vanity(args) => vanity(args, settings),
        Command::Pow(args) => pow(args, settings),
        Command::Devices(args) => devices(args.json),
        Command::Check(args) => check(args, settings),
        Command::Config(args) => config_command(args, settings),
        Command::Log(args) => log_command(args.action, settings),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_run_volume_covers_a_startup_and_check_run() {
        use ngrind::log::{
            MEASURED_BYTES_PER_RUN, MEASURED_CPU_RUN_BYTES, MEASURED_GPU_RUN_BYTES, block_size,
            rotation_bytes,
        };
        let dir = std::env::temp_dir().join(format!("ngrind-run-volume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config {
            log_dir: Some(dir.clone()),
            ..Config::default()
        };
        let settings = Settings {
            config,
            found_file: None,
            warnings: Vec::new(),
        };
        let (path, handle) = ngrind::log::init_with(&dir, Level::Info, 0);
        log_startup(&settings, &path);
        let cli = Cli::try_parse_from(["ngrind", "check"]).unwrap();
        run(cli.command, &settings).unwrap();
        handle.flush();
        let written = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let block = block_size(&dir).max(1);
        let rotation = rotation_bytes(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let smallest = MEASURED_CPU_RUN_BYTES.min(MEASURED_GPU_RUN_BYTES);
        let largest = MEASURED_CPU_RUN_BYTES.max(MEASURED_GPU_RUN_BYTES);
        assert!(written > 0, "nothing was written to {}", path.display());
        assert!(
            MEASURED_BYTES_PER_RUN >= written,
            "shipped {MEASURED_BYTES_PER_RUN} bytes, a startup and check run wrote {written}"
        );
        assert!(
            (smallest..=largest).contains(&MEASURED_BYTES_PER_RUN),
            "shipped {MEASURED_BYTES_PER_RUN} bytes, measured runs {smallest} to {largest}"
        );
        assert!(
            rotation >= written && rotation <= largest.div_ceil(block) * block,
            "rotation {rotation}, written {written}, largest run {largest}, block {block}"
        );
    }

    #[test]
    fn reads_an_nsec_from_a_stream() {
        let nsec = keys::nsec(&[7u8; 32]);
        let mut read = std::io::Cursor::new(format!("{nsec}\nand more\n"));
        assert_eq!(read_secret(&mut read).unwrap(), [7u8; 32]);
    }

    #[test]
    fn reads_a_hex_secret_from_a_stream() {
        let mut read = std::io::Cursor::new(format!("0x{}\n", keys::hex(&[9u8; 32])));
        assert!(read_secret(&mut read).is_err());
        let mut read = std::io::Cursor::new(format!("{}\n", keys::hex(&[9u8; 32])));
        assert_eq!(read_secret(&mut read).unwrap(), [9u8; 32]);
    }

    #[test]
    fn rejects_a_stream_without_a_secret() {
        let mut npub = std::io::Cursor::new(keys::npub(&[7u8; 32]));
        assert!(read_secret(&mut npub).is_err());
        let mut empty = std::io::Cursor::new("");
        assert!(read_secret(&mut empty).is_err());
    }
}