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

## FFmpeg (External Runtime Process)
- Source: https://github.com/FFmpeg/FFmpeg (tag `n7.1.1`)
- Linked encoder: [x264](https://code.videolan.org/videolan/x264) (static), [nv-codec-headers](https://github.com/FFmpeg/nv-codec-headers), [AMF](https://github.com/GPUOpen-LibrariesAndSDKs/AMF), [libvpl](https://github.com/intel/libvpl)
- License: GPL v2+ (applies to the standalone `ffmpeg.exe` binary; SeShotRec itself remains MIT and invokes `ffmpeg.exe` as a separate external process)
- Reproducible build script: [`.github/workflows/build-ffmpeg-mini.yml`](.github/workflows/build-ffmpeg-mini.yml)
- Note: FFmpeg binaries are not committed to this Git repository. Release installers embed the prebuilt compact binary from the `ffmpeg-runtime` GitHub release.
