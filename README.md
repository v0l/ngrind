# ngrind

Mines vanity npubs and NIP-13 proof of work events on the GPU or the CPU. Three backends, picked at run time:

| backend | for | notes |
|---|---|---|
| `cuda` | NVIDIA | kernels built by `nvcc`, loaded through `cudarc`. Fastest by a wide margin. |
| `wgpu` | any GPU with Vulkan, Metal or DirectX 12, and the browser (WebGPU) | WGSL shaders. No toolkit needed. |
| `cpu` | everything | |

`auto` (the default) picks cuda if there is an NVIDIA driver, then a hardware wgpu adapter, then the cpu. A binary does not link `libcudart` and runs on a machine with no NVIDIA driver.

| crate | what |
|---|---|
| `ngrind` | library: the miners, event templates, key and pattern handling |
| `ngrind-cli` | the `ngrind` command |
| `ngrind-ui` | window in the bench-suite style, with a backend toggle that works mid-run |
| `ngrind-web` | the full `ngrind-ui` app in the browser, with the wgpu and cpu backends |

## Compared with rummage and rana

Measured on one machine: an RTX PRO 6000 Blackwell Max-Q (shared with other work, so GPU figures vary by about 20 %) and 48 CPU threads. Vanity rates are for an npub prefix, PoW for a short kind 1 note.

| | vanity keys | proof of work | GPU | in the browser |
|---|---|---|---|---|
| ngrind, cuda | 14 Gkeys/s | 7 to 11 GH/s | NVIDIA | no |
| ngrind, wgpu | 2.3 to 2.5 Gkeys/s | 5 to 7.5 GH/s | any (Vulkan, Metal, DX12, WebGPU) | yes |
| ngrind, cpu | 18 Mkeys/s | 0.65 GH/s | none | yes, with worker threads |
| rummage (C++ and CUDA) | 217 Mkeys/s | none | NVIDIA | no |
| rana 0.5.5 | 1.2 to 1.4 Mkeys/s | none | none | no |

On an Apple M1 Pro (MacBook Pro, 10 cores, 16 GB) the wgpu backend runs on Metal:

| ngrind on M1 Pro | vanity keys | proof of work |
|---|---|---|
| wgpu (Metal) | 152 Mkeys/s | 370 MH/s |
| cpu, 10 threads | 2.9 Mkeys/s | 40 MH/s |

rummage only searches for vanity keys. The vanity gap is the method: rummage and rana compute every key with a full scalar multiplication, while ngrind steps along the curve from a random point and shares one field inversion across each batch of keys, as VanitySearch does. rana uses every core, but each key goes through the generic `nostr-sdk` key path.

`--checkpoint` still uses the older scalar-multiply kernel (about 240 Mkeys/s), because its saved offsets follow that kernel's search order.

## Install

Debian and Ubuntu, from the signed apt repository (amd64 and arm64):

```bash
sudo install -d -m 0755 /etc/apt/keyrings
sudo curl -fsSL -o /etc/apt/keyrings/v0l-apt.gpg https://apt.v0l.io/key.gpg
sudo tee /etc/apt/sources.list.d/v0l.sources >/dev/null <<'EOF'
Types: deb
URIs: https://apt.v0l.io
Suites: stable
Components: main
Signed-By: /etc/apt/keyrings/v0l-apt.gpg
EOF
sudo apt update && sudo apt install ngrind
```

Arch Linux, from the AUR: `yay -S ngrind-bin`. Each GitHub release also carries the `.deb`, tar.gz archives for Linux and macOS and a zip for Windows, each with a `.sha256` file. The `.deb` and apt package install `ngrind` and `ngrind-ui`; pre-release tags (`-rc`) are not published to apt or the AUR.

## Build

```bash
cargo build --release
cargo build --release --no-default-features --features wgpu
cargo build --release --no-default-features
./ngrind-web/build.sh
./ngrind-web/deploy.sh
```

The first needs the CUDA toolkit (`nvcc`) and builds kernels for the architectures `nvidia-smi` reports. The second needs no CUDA. The third is cpu only. `ngrind-web/build.sh` builds the full egui app for the browser into `target/web`, with the wgpu and cpu backends. Like gcad it uses worker threads, so it needs nightly with `rust-src`, `clang` for the secp256k1 C code, and a page served with COOP/COEP headers (`ngrind-web/_headers`, or `python3 ngrind-web/serve.py`). `deploy.sh` publishes it to https://ngrind.pages.dev.

Build settings, all optional environment variables: `NGRIND_CUDA_ARCHS` (for example `86,89,120`), `NGRIND_BLOCKS`, `NGRIND_THREADS`, `NGRIND_KEYS_PER_THREAD`, `NGRIND_POW_THREADS`, `NGRIND_POW_WAVES`, `CUDA_PATH`.

## Use

```bash
ngrind devices
ngrind vanity --prefix alice --device wgpu
ngrind vanity --prefix alice --count 3
ngrind vanity --prefix ac --suffix q --device cpu
ngrind vanity --hex --prefix cafe
ngrind vanity --prefix satoshi --checkpoint run.ckpt
ngrind pow --file note.json --difficulty 28 --nsec nsec1...
ngrind pow --file note.json --difficulty 28 --nsec-stdin
ngrind pow --file note.json --difficulty 28 --nsec-file key.txt
ngrind pow --event '{"pubkey":"...","kind":1,"content":"gm"}' --difficulty 24 --fast
```

Found keys print to stdout. Progress, speed and the chance of a hit so far go to stderr every five seconds. With `--checkpoint` the search is sequential and resumable (cuda only). The checkpoint holds the search offset, so keep it private (mode 0600).

An `--nsec` given on the command line is visible to every process on the machine (`ps`, `/proc/<pid>/cmdline`) and stays in the shell history. `--nsec-stdin` reads the key from the first line of standard input and `--nsec-file` from the first line of a file; both keep the key out of argv:

```bash
echo "nsec1..." | ngrind pow --file note.json --difficulty 28 --nsec-stdin
```

## Headless commands, logging and the config file

The `ngrind` command is headless, so an agent can drive it without a window. It prints what it read and what it chose, and keeps a rotating log for diagnosis:

```bash
ngrind check                 # the backends found and the one chosen, no run started
ngrind check --json          # the same as JSON
ngrind devices [--json]      # the device list
ngrind config [--json]       # the settings in use, from the config file and the arguments
ngrind log path              # where the log file is
ngrind log tail [--lines N]  # the last lines, keys scrubbed
ngrind log export [--to P]   # a copy with keys scrubbed, to a file or stdout
ngrind log level             # the level in use and where it came from
```

An unknown argument prints the usage and exits, it never starts a run. Found keys still print to stdout and progress still goes to stderr; the log is for diagnosis only.

Every run writes a rotating log. It records a startup block (version, platform, log path, level, the settings, the full device list and the backend chosen), a line when a search starts and ends with its duration, and any error with its cause. A mined key, a seed or an nsec is scrubbed before it reaches the log, in the file and in `log tail` and `log export`; the public npub is not secret and is left alone. The level is set by `--log-level`, by `NGRIND_LOG`, or by `log_level` in the config file; the environment wins over the file.

The config file is read once at start and edited by hand, the headless style. It lives at `$XDG_CONFIG_HOME/ngrind/config.toml` (or `~/.config/ngrind/config.toml`), `NGRIND_CONFIG` or `--config` override the path. An unknown key, a wrong type or an unknown device is an error that names the key; the file never holds a secret.

```toml
device = "cpu"        # auto, cuda, wgpu or cpu
gpu = 0               # which device of that kind when there is more than one
threads = 8           # omit to use every core
count = 1             # how many hits to stop at
difficulty = 20       # pow difficulty in bits, 1 to 256
fast = false          # the fast pow layout
log_level = "info"    # off, error, warn, info, debug or trace
log_dir = ""          # omit for the default data directory
log_keep = 0          # rotated files to keep, 0 for the derived count
```

**Logging choice.** The file part comes from [`flexi_logger`](https://crates.io/crates/flexi_logger) behind the standard [`log`](https://crates.io/crates/log) facade. It was picked over the alternatives below: it gives rotation by size with a kept count, an asynchronous non-blocking writer that never stalls a mining thread, a level changeable at run time, and it runs on Linux, macOS and Windows with no build cost. The library does the file, rotation and I/O; the code here adds only what no library gives: the panic hook (cause and backtrace), the redaction step (`scrub`), the startup block, and the `log path|tail|export|level` commands.

| candidate | licence | last release | platforms | build cost | why not |
|---|---|---|---|---|---|
| `flexi_logger` | MIT or Apache-2.0 | 0.32.1, Nov 2025 | Linux, macOS, Windows | none, one crate | picked |
| `tracing` + `tracing-appender` | MIT or Apache-2.0 | 0.2.6 | Linux, macOS, Windows | pulls the whole tracing stack | heavier than this needs, the code uses the `log` facade |
| `fern` | MIT or Apache-2.0 | 0.7.1 | Linux, macOS, Windows | one crate | no size-based rotation with a kept count, no async writer |

The rotation size and the kept count are derived, not chosen. On 16 Dec 2026 two runs at the default level were measured: `ngrind vanity --device cpu --prefix a --count 1` wrote 1120 bytes over 15 lines, and `~/.agents/bin/gpu-run 1 -- ngrind vanity --device wgpu --gpu 1 --prefix a --count 1` wrote 1406 bytes over 17 lines (wgpu index 1 is GPU1, since Vulkan ignores `CUDA_VISIBLE_DEVICES`). A rerun with a shorter `--log-dir` wrote 1100 and 1395 bytes, as the startup block prints the log path. The larger of the two, 1406 bytes, is `MEASURED_BYTES_PER_RUN` in `ngrind/src/log.rs`, held as `MEASURED_CPU_RUN_BYTES` and `MEASURED_GPU_RUN_BYTES`. The rotation size is that burst rounded up to the log directory file system's block size (`st_blksize`, read at run time), so a run never rotates mid run. The kept count is the retention window over the rotation size. The window is 1 MiB, a stated default and not a measurement: it keeps the log directory near a megabyte of history whatever the block size, and `log_keep` in the config file or `NGRIND_LOG_KEEP` overrides the derived count. The test `the_shipped_run_volume_covers_a_startup_and_check_run` runs a startup block and a `check` in process, and fails when the shipped figure is below what that run wrote or outside the two measured runs.

## Credits

The secp256k1 device maths in `ngrind/kernels/GPUMath.h` is from [VanitySearch](https://github.com/JeanLucPons/VanitySearch) by Jean Luc Pons (GPL-3.0). The stepped vanity search (`ngrind/kernels/step.cu` and its WGSL twin) is ngrind's own code, but it follows VanitySearch's method: walk out from a centre point in both directions and share one field inversion across the group. The scalar-multiply vanity kernel kept for `--checkpoint` (`ngrind/kernels/vanity.cu`) is from [rummage](https://github.com/rossbates/rummage) by rossbates (MIT, see `NOTICE`). Licensed GPL-3.0-or-later.
