# Changelog

All notable changes to ngrind are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.1] - 2026-12-09

### Changed
- The native window now draws with wgpu instead of OpenGL.
- At startup the window checks that it can actually draw, and picks a graphics backend that works if the first one does not.
- The web build no longer pulls in the git library, which fixes the failing web build.
- Release builds now upload a source archive.

## [0.2.0] - 2026-11-16

### Added
- `ngrind pow --nsec-stdin` and `--nsec-file <path>`, which read the signing key
  from standard input or a file instead of the command line, where `ps`,
  `/proc/<pid>/cmdline` and the shell history can see it. `--nsec` still works
  and now prints a warning.

### Changed
- tokio is updated past RUSTSEC-2026-0384.
- A `deny.toml` checks advisories, licences and sources.
- CI and release workflows pin every GitHub Action to a commit SHA and
  run with least-privilege `permissions` (only the release job can write).

## [0.1.2] - 2026-11-16

### Fixed
- The CUDA proof of work miner keeps its device and pinned buffers across `init` calls instead of allocating them on every refresh, so a long running miner no longer allocates under memory pressure.

### Changed
- The notification at the bottom of the window is now a toast with a fixed width range, and its dismiss button no longer wraps.

## [0.1.1] - 2026-10-31

### Changed
- egui and eframe 0.37, which keeps the window running on Wayland when its workspace is hidden.

## [0.1.0] - 2026-10-20

### Added
- Vanity npub and hex key search, and NIP-13 proof of work, on three backends: cuda, wgpu and cpu.
- A stepped CUDA vanity kernel, about 14 Gkeys/s on an RTX PRO 6000.
- WGSL shaders for any GPU with Vulkan, Metal, DirectX 12 or WebGPU.
- `ngrind` command line tool, with resumable sequential search on cuda (`--checkpoint`).
- `ngrind-ui` window in the bench-suite style, with a backend toggle that works mid-run.
- The full window app in the browser at https://ngrind.pages.dev, with the wgpu and cpu backends.
- Release archives for Linux, macOS and Windows, a macOS `.dmg` and a Windows `.msi`.

[Unreleased]: https://github.com/v0l/ngrind/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/v0l/ngrind/releases/tag/v0.1.0
