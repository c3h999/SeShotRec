# Third-Party Notices

SeShotRec incorporates or interacts with the following third-party open-source projects:

## Iconoir Icons
- Source: https://iconoir.com / https://github.com/iconoir-icons/iconoir
- License: MIT License
- Copyright (c) 2021 Luca Burgio

## Rust Crates
- `windows` / `windows-core` (Microsoft) — MIT / Apache-2.0
- `serde` / `serde_json` — MIT / Apache-2.0
- `png` / `jpeg-encoder` — MIT / Apache-2.0
- `zstd` (zstd-safe / Facebook Zstandard) — MIT / BSD-3-Clause
- `winresource` — MIT

## FFmpeg (External Runtime Dependency)
- Source: https://ffmpeg.org
- License: LGPL v2.1+ / GPL v2+ (depending on user-installed build)
- Note: FFmpeg binaries are not bundled inside this source repository. SeShotRec invokes a locally installed `ffmpeg.exe` process.
