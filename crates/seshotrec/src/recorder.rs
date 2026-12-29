//! FFmpeg video capture with GPU hardware encoder auto-detection (NVENC/QSV/AMF -> libx264),
//! native WASAPI audio muxing, and pause/resume segment concatenation.

use crate::wasapi::SegmentAudioRecorder;
use ssr_core::paths::{local_app_data_dir, utc_now_secs};
use ssr_core::region::CaptureRegion;
use ssr_core::settings::{EncoderPreference, VideoQualityPreset};
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TEMP_PREFIX: &str = "SeShotRec_";

#[derive(Debug, Clone)]
pub struct RecordingOptions {
    pub region: CaptureRegion,
    pub output_path: PathBuf,
    pub fps: i32,
    pub quality: VideoQualityPreset,
    pub encoder: EncoderPreference,
    pub show_cursor: bool,
    pub record_system_audio: bool,
    pub record_microphone: bool,
    pub microphone_device_id: String,
}

#[derive(Debug, Clone)]
struct SegmentRecord {
    video_path: PathBuf,
    sys_audio_path: Option<PathBuf>,
    mic_audio_path: Option<PathBuf>,
}

static CACHED_ENCODER: Mutex<Option<(String, String)>> = Mutex::new(None);

pub fn resolve_ffmpeg_path(configured: &str) -> Option<PathBuf> {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [dir.join("ffmpeg.exe"), dir.join("ffmpeg").join("ffmpeg.exe")] {
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }

    if let Ok(path_env) = std::env::var("PATH") {
        for dir in path_env.split(';') {
            let d = dir.trim();
            if d.is_empty() {
                continue;
            }
            let cand = Path::new(d).join("ffmpeg.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    let local = local_app_data_dir();
    let winget_link = local.join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe");
    if winget_link.is_file() {
        return Some(winget_link);
    }

    let winget_pkgs = local.join("Microsoft").join("WinGet").join("Packages");
    if let Ok(entries) = fs::read_dir(&winget_pkgs) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) {
                    if name.contains("ffmpeg") {
                        if let Some(found) = find_file_recursive(&p, "ffmpeg.exe", 4) {
                            return Some(found);
                        }
                    }
                }
            }
        }
    }
    None
}

fn find_file_recursive(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(n) = p.file_name() {
                if n.to_string_lossy().eq_ignore_ascii_case(target) {
                    return Some(p);
                }
            }
        } else if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn select_best_video_encoder(ffmpeg_path: &Path, pref: EncoderPreference) -> String {
    if pref == EncoderPreference::CpuX264 {
        return "libx264".to_string();
    }
    let ff_key = ffmpeg_path.to_string_lossy().to_ascii_lowercase();
    if let Ok(guard) = CACHED_ENCODER.lock() {
        if let Some((cached_ff, cached_enc)) = &*guard {
            if cached_ff == &ff_key {
                return cached_enc.clone();
            }
        }
    }

    let mut selected = "libx264".to_string();
    for cand in ["h264_nvenc", "h264_qsv", "h264_amf"] {
        if probe_encoder(ffmpeg_path, cand) {
            selected = cand.to_string();
            break;
        }
    }

    if let Ok(mut guard) = CACHED_ENCODER.lock() {
        *guard = Some((ff_key, selected.clone()));
    }
    selected
}

fn probe_encoder(ffmpeg_path: &Path, encoder: &str) -> bool {
    let args = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=128x128:d=0.1",
        "-frames:v",
        "1",
        "-c:v",
        encoder,
        "-f",
        "null",
        "-",
    ];
    run_ffmpeg_with_timeout(ffmpeg_path, &args, Duration::from_secs(4))
        .map(|(code, _)| code == 0)
        .unwrap_or(false)
}

pub fn build_encoder_args(encoder: &str, quality: VideoQualityPreset) -> Vec<&'static str> {
    match encoder {
        "h264_nvenc" => match quality {
            VideoQualityPreset::High => vec!["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", "19", "-b:v", "0"],
            VideoQualityPreset::Medium => vec!["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", "24", "-b:v", "0"],
            VideoQualityPreset::Compact => vec!["-c:v", "h264_nvenc", "-preset", "p3", "-rc", "vbr", "-cq", "29", "-b:v", "0"],
        },
        "h264_qsv" => match quality {
            VideoQualityPreset::High => vec!["-c:v", "h264_qsv", "-preset", "fast", "-global_quality", "20"],
            VideoQualityPreset::Medium => vec!["-c:v", "h264_qsv", "-preset", "fast", "-global_quality", "25"],
            VideoQualityPreset::Compact => vec!["-c:v", "h264_qsv", "-preset", "veryfast", "-global_quality", "30"],
        },
        "h264_amf" => match quality {
            VideoQualityPreset::High => vec!["-c:v", "h264_amf", "-quality", "balanced", "-rc", "cqp", "-qp_i", "20", "-qp_p", "22"],
            VideoQualityPreset::Medium => vec!["-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", "25", "-qp_p", "27"],
            VideoQualityPreset::Compact => vec!["-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", "30", "-qp_p", "32"],
        },
        _ => match quality {
            VideoQualityPreset::High => vec!["-c:v", "libx264", "-preset", "veryfast", "-crf", "19"],
            VideoQualityPreset::Medium => vec!["-c:v", "libx264", "-preset", "veryfast", "-crf", "24"],
            VideoQualityPreset::Compact => vec!["-c:v", "libx264", "-preset", "ultrafast", "-crf", "29"],
        },
    }
}

pub fn cleanup_orphaned_temp_dirs() {
    if let Ok(entries) = fs::read_dir(std::env::temp_dir()) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().map(|n| n.to_string_lossy()) {
                    if name.starts_with(TEMP_PREFIX) && !name.eq_ignore_ascii_case("SeShotRec_Updates") {
                        let _ = fs::remove_dir_all(&p);
                    }
                }
            }
        }
    }
}

pub struct VideoRecorder {
    options: RecordingOptions,
    ffmpeg_path: PathBuf,
    encoder: String,
    temp_dir: PathBuf,
    segments: Vec<SegmentRecord>,
    segment_index: usize,
    active_ffmpeg: Option<Child>,
    active_audio: Option<SegmentAudioRecorder>,
    current_video_path: Option<PathBuf>,
    accumulated: Duration,
    segment_started_at: Option<Instant>,
    paused: bool,
}

impl VideoRecorder {
    pub fn start(options: RecordingOptions, configured_ffmpeg: &str) -> Result<Self, String> {
        let ffmpeg_path = resolve_ffmpeg_path(configured_ffmpeg).ok_or_else(|| {
            "FFmpeg не найден. Установите FFmpeg (winget install Gyan.FFmpeg.Essentials) или укажите путь к ffmpeg.exe в настройках.".to_string()
        })?;

        let encoder = select_best_video_encoder(&ffmpeg_path, options.encoder);
        let temp_dir = std::env::temp_dir().join(format!("{TEMP_PREFIX}{}", utc_now_secs()));
        fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;

        let mut rec = Self {
            options,
            ffmpeg_path,
            encoder,
            temp_dir,
            segments: Vec::new(),
            segment_index: 0,
            active_ffmpeg: None,
            active_audio: None,
            current_video_path: None,
            accumulated: Duration::ZERO,
            segment_started_at: None,
            paused: false,
        };
        rec.start_segment()?;
        Ok(rec)
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn elapsed(&self) -> Duration {
        match self.segment_started_at {
            Some(st) if !self.paused => self.accumulated + st.elapsed(),
            _ => self.accumulated,
        }
    }

    pub fn options(&self) -> &RecordingOptions {
        &self.options
    }

    pub fn pause(&mut self) {
        if self.paused {
            return;
        }
        if let Some(st) = self.segment_started_at.take() {
            self.accumulated += st.elapsed();
        }
        self.stop_current_segment();
        self.paused = true;
    }

    pub fn resume(&mut self) -> Result<(), String> {
        if !self.paused {
            return Ok(());
        }
        self.start_segment()?;
        self.paused = false;
        Ok(())
    }

    pub fn cancel(mut self) {
        self.stop_current_segment();
        let _ = fs::remove_dir_all(&self.temp_dir);
    }

    /// Stops capture and returns a self-contained finalizer job that can run on a background thread.
    pub fn finish_capture(mut self) -> FinalizeJob {
        if !self.paused {
            if let Some(st) = self.segment_started_at.take() {
                self.accumulated += st.elapsed();
            }
            self.stop_current_segment();
        }
        FinalizeJob {
            ffmpeg_path: self.ffmpeg_path.clone(),
            temp_dir: self.temp_dir.clone(),
            output_path: self.options.output_path.clone(),
            segments: std::mem::take(&mut self.segments),
        }
    }

    fn start_segment(&mut self) -> Result<(), String> {
        let seg_base = self.temp_dir.join(format!("seg_{:03}", self.segment_index));
        self.segment_index += 1;
        let video_path = PathBuf::from(format!("{}_v.mp4", seg_base.to_string_lossy()));

        let reg = self.options.region;
        let fps_str = self.options.fps.to_string();
        let size_str = format!("{}x{}", reg.width, reg.height);

        let mut args: Vec<String> = vec![
            "-y".into(),
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-f".into(),
            "gdigrab".into(),
            "-framerate".into(),
            fps_str.clone(),
            "-draw_mouse".into(),
            if self.options.show_cursor { "1" } else { "0" }.into(),
            "-offset_x".into(),
            reg.x.to_string(),
            "-offset_y".into(),
            reg.y.to_string(),
            "-video_size".into(),
            size_str,
            "-i".into(),
            "desktop".into(),
            "-vf".into(),
            "format=yuv420p".into(),
        ];
        for a in build_encoder_args(&self.encoder, self.options.quality) {
            args.push(a.to_string());
        }
        args.push("-r".into());
        args.push(fps_str);
        args.push(video_path.to_string_lossy().into_owned());

        let audio = SegmentAudioRecorder::start(
            self.options.record_system_audio,
            self.options.record_microphone,
            &self.options.microphone_device_id,
            &seg_base,
        );

        let child = Command::new(&self.ffmpeg_path)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Не удалось запустить FFmpeg: {e}"))?;

        self.active_audio = Some(audio);
        self.active_ffmpeg = Some(child);
        self.current_video_path = Some(video_path);
        self.segment_started_at = Some(Instant::now());
        Ok(())
    }

    fn stop_current_segment(&mut self) {
        let child = self.active_ffmpeg.take();
        let mut audio = self.active_audio.take();
        let video_path = self.current_video_path.take();

        if let Some(mut proc) = child {
            if let Some(mut stdin) = proc.stdin.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                match proc.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(40));
                    }
                    _ => {
                        let _ = proc.kill();
                        let _ = proc.wait();
                        break;
                    }
                }
            }
        }

        let (sys_audio_path, mic_audio_path) = match audio.as_mut() {
            Some(a) => a.stop(),
            None => (None, None),
        };

        if let Some(vp) = video_path {
            self.segments.push(SegmentRecord {
                video_path: vp,
                sys_audio_path,
                mic_audio_path,
            });
        }
    }
}

impl Drop for VideoRecorder {
    fn drop(&mut self) {
        self.stop_current_segment();
    }
}

pub struct FinalizeJob {
    ffmpeg_path: PathBuf,
    temp_dir: PathBuf,
    output_path: PathBuf,
    segments: Vec<SegmentRecord>,
}

impl FinalizeJob {
    pub fn run(self) -> Result<PathBuf, String> {
        let res = self.run_inner();
        let _ = fs::remove_dir_all(&self.temp_dir);
        res
    }

    fn run_inner(&self) -> Result<PathBuf, String> {
        if let Some(parent) = self.output_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }

        let valid: Vec<&SegmentRecord> = self
            .segments
            .iter()
            .filter(|s| fs::metadata(&s.video_path).map(|m| m.len() > 0).unwrap_or(false))
            .collect();

        if valid.is_empty() {
            return Err("Не удалось записать видеопоток.".to_string());
        }

        if valid.len() == 1 {
            mux_segment(&self.ffmpeg_path, valid[0], &self.output_path, true)?;
        } else {
            let mut muxed_paths = Vec::with_capacity(valid.len());
            for (i, seg) in valid.iter().enumerate() {
                let mp = self.temp_dir.join(format!("muxed_{i:03}.mp4"));
                mux_segment(&self.ffmpeg_path, seg, &mp, false)?;
                muxed_paths.push(mp);
            }

            let list_file = self.temp_dir.join("concat.txt");
            let mut list_content = String::new();
            for p in &muxed_paths {
                let norm = p.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
                list_content.push_str(&format!("file '{norm}'\n"));
            }
            fs::write(&list_file, list_content).map_err(|e| e.to_string())?;

            let list_s = list_file.to_string_lossy().into_owned();
            let out_s = self.output_path.to_string_lossy().into_owned();
            let args = [
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
                &list_s,
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                &out_s,
            ];
            let (code, err) = run_ffmpeg_with_timeout(&self.ffmpeg_path, &args, Duration::from_secs(120))?;
            if code != 0 {
                return Err(format!("Ошибка склейки видео (код {code}): {err}"));
            }
        }

        Ok(self.output_path.clone())
    }
}

fn mux_segment(
    ffmpeg_path: &Path,
    seg: &SegmentRecord,
    target_path: &Path,
    add_faststart: bool,
) -> Result<(), String> {
    let has_sys = seg.sys_audio_path.as_ref().map(|p| p.is_file()).unwrap_or(false);
    let has_mic = seg.mic_audio_path.as_ref().map(|p| p.is_file()).unwrap_or(false);

    let vp = seg.video_path.to_string_lossy().into_owned();
    let out = target_path.to_string_lossy().into_owned();

    if !has_sys && !has_mic {
        if add_faststart {
            let args = [
                "-y", "-hide_banner", "-loglevel", "error", "-i", &vp, "-c", "copy", "-movflags",
                "+faststart", &out,
            ];
            if run_ffmpeg_with_timeout(ffmpeg_path, &args, Duration::from_secs(60))
                .map(|(c, _)| c == 0)
                .unwrap_or(false)
            {
                return Ok(());
            }
        }
        fs::copy(&seg.video_path, target_path).map_err(|e| e.to_string())?;
        return Ok(());
    }

    let mut args: Vec<String> = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
    ];

    if has_sys && has_mic {
        args.extend([
            "-i".into(),
            vp,
            "-i".into(),
            seg.sys_audio_path.as_ref().unwrap().to_string_lossy().into_owned(),
            "-i".into(),
            seg.mic_audio_path.as_ref().unwrap().to_string_lossy().into_owned(),
            "-filter_complex".into(),
            "[1:a]aresample=48000,aformat=channel_layouts=stereo[s];[2:a]aresample=48000,aformat=channel_layouts=stereo[m];[s][m]amix=inputs=2:duration=longest:dropout_transition=0:normalize=0,alimiter=limit=0.95[aout]".into(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "[aout]".into(),
            "-c:v".into(),
            "copy".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "192k".into(),
            "-shortest".into(),
        ]);
    } else {
        let ap = if has_sys {
            seg.sys_audio_path.as_ref().unwrap()
        } else {
            seg.mic_audio_path.as_ref().unwrap()
        };
        args.extend([
            "-i".into(),
            vp,
            "-i".into(),
            ap.to_string_lossy().into_owned(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "1:a:0".into(),
            "-c:v".into(),
            "copy".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "192k".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            "-shortest".into(),
        ]);
    }

    if add_faststart {
        args.push("-movflags".into());
        args.push("+faststart".into());
    }
    args.push(out);

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    if run_ffmpeg_with_timeout(ffmpeg_path, &arg_refs, Duration::from_secs(120))
        .map(|(c, _)| c == 0)
        .unwrap_or(false)
    {
        Ok(())
    } else {
        // Fallback: preserve video even if audio mux fails
        fs::copy(&seg.video_path, target_path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn run_ffmpeg_with_timeout(
    ffmpeg_path: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(i32, String), String> {
    let mut child = Command::new(ffmpeg_path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut err = String::new();
                if let Some(mut s) = child.stderr.take() {
                    use std::io::Read;
                    let _ = s.read_to_string(&mut err);
                }
                return Ok((status.code().unwrap_or(-1), err));
            }
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Превышено время ожидания FFmpeg.".to_string());
            }
        }
    }
}
