//! Native Windows WASAPI audio capture (system loopback + microphone) to WAV files
//! with zero external audio runtime dependencies.

use ssr_core::settings::to_wide_null;
use std::fs::{self, File};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eMultimedia, eRender, IAudioCaptureClient, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE,
    WAVEFORMATEXTENSIBLE,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};

const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

#[derive(Debug, Clone)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
}

/// Enumerates active Windows capture (microphone) endpoints via WASAPI IMMDeviceEnumerator.
pub fn enumerate_microphones() -> Vec<AudioDeviceInfo> {
    let mut out = Vec::new();
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();

        if let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        {
            if let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
                let count = collection.GetCount().unwrap_or(0);
                for i in 0..count {
                    if let Ok(dev) = collection.Item(i) {
                        let id = dev
                            .GetId()
                            .ok()
                            .and_then(|pw| {
                                let s = pw.to_string().ok();
                                CoTaskMemFree(Some(pw.0 as *const _));
                                s
                            })
                            .unwrap_or_default();
                        let name = device_friendly_name(&dev).unwrap_or_else(|| "Микрофон".to_string());
                        if !id.is_empty() {
                            out.push(AudioDeviceInfo { id, name });
                        }
                    }
                }
            }
        }

        if should_uninit {
            CoUninitialize();
        }
    }
    out
}

unsafe fn device_friendly_name(dev: &IMMDevice) -> Option<String> {
    let store = dev.OpenPropertyStore(STGM_READ).ok()?;
    let mut prop = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
    let val = prop.to_string();
    let _ = PropVariantClear(&mut prop);
    if val.is_empty() { None } else { Some(val) }
}

pub struct SegmentAudioRecorder {
    stop_flag: Arc<AtomicBool>,
    sys_thread: Option<JoinHandle<()>>,
    mic_thread: Option<JoinHandle<()>>,
    pub system_audio_path: Option<PathBuf>,
    pub mic_audio_path: Option<PathBuf>,
}

impl SegmentAudioRecorder {
    pub fn start(
        record_system: bool,
        record_mic: bool,
        mic_device_id: &str,
        segment_base: &Path,
    ) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let mut sys_thread = None;
        let mut mic_thread = None;
        let mut system_audio_path = None;
        let mut mic_audio_path = None;

        if record_system {
            let path = PathBuf::from(format!("{}_sys.wav", segment_base.to_string_lossy()));
            let p_clone = path.clone();
            let flag = stop_flag.clone();
            sys_thread = Some(thread::spawn(move || {
                let _ = capture_wasapi_loop(true, None, &p_clone, &flag);
            }));
            system_audio_path = Some(path);
        }

        if record_mic {
            let path = PathBuf::from(format!("{}_mic.wav", segment_base.to_string_lossy()));
            let p_clone = path.clone();
            let dev_id = if mic_device_id.trim().is_empty() {
                None
            } else {
                Some(mic_device_id.trim().to_string())
            };
            let flag = stop_flag.clone();
            mic_thread = Some(thread::spawn(move || {
                let _ = capture_wasapi_loop(false, dev_id.as_deref(), &p_clone, &flag);
            }));
            mic_audio_path = Some(path);
        }

        Self {
            stop_flag,
            sys_thread,
            mic_thread,
            system_audio_path,
            mic_audio_path,
        }
    }

    pub fn stop(&mut self) -> (Option<PathBuf>, Option<PathBuf>) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.sys_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.mic_thread.take() {
            let _ = h.join();
        }

        let valid = |opt: &Option<PathBuf>| -> Option<PathBuf> {
            let p = opt.as_ref()?;
            let meta = fs::metadata(p).ok()?;
            if meta.len() > 64 {
                Some(p.clone())
            } else {
                let _ = fs::remove_file(p);
                None
            }
        };

        (valid(&self.system_audio_path), valid(&self.mic_audio_path))
    }
}

impl Drop for SegmentAudioRecorder {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn capture_wasapi_loop(
    is_loopback: bool,
    device_id: Option<&str>,
    out_path: &Path,
    stop_flag: &AtomicBool,
) -> Result<(), String> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();
        let res = capture_wasapi_inner(is_loopback, device_id, out_path, stop_flag);
        if should_uninit {
            CoUninitialize();
        }
        res
    }
}

unsafe fn capture_wasapi_inner(
    is_loopback: bool,
    device_id: Option<&str>,
    out_path: &Path,
    stop_flag: &AtomicBool,
) -> Result<(), String> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;

    let device: IMMDevice = if is_loopback {
        enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .or_else(|_| enumerator.GetDefaultAudioEndpoint(eRender, eConsole))
            .map_err(|e| e.to_string())?
    } else if let Some(id) = device_id {
        let wide = to_wide_null(id);
        enumerator
            .GetDevice(PCWSTR(wide.as_ptr()))
            .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))
            .map_err(|e| e.to_string())?
    } else {
        enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eMultimedia))
            .map_err(|e| e.to_string())?
    };

    let audio_client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
    let mix_fmt_ptr = audio_client.GetMixFormat().map_err(|e| e.to_string())?;
    let wfx = *mix_fmt_ptr;

    let mut is_float = wfx.wFormatTag == WAVE_FORMAT_IEEE_FLOAT as u16;
    if wfx.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16 {
        let ext = *(mix_fmt_ptr as *const WAVEFORMATEXTENSIBLE);
        let sub_format = std::ptr::addr_of!(ext.SubFormat).read_unaligned();
        is_float = sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    }

    let channels = wfx.nChannels;
    let sample_rate = wfx.nSamplesPerSec;
    let bits_per_sample = wfx.wBitsPerSample;
    let block_align = wfx.nBlockAlign;

    let flags = if is_loopback {
        AUDCLNT_STREAMFLAGS_LOOPBACK
    } else {
        0
    };
    let hns_buffer_duration: i64 = 1_000_000; // 100 ms buffer

    let init_res = audio_client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        flags,
        hns_buffer_duration,
        0,
        mix_fmt_ptr,
        None,
    );
    CoTaskMemFree(Some(mix_fmt_ptr as *const _));
    init_res.map_err(|e| e.to_string())?;

    let capture_client: IAudioCaptureClient =
        audio_client.GetService().map_err(|e| e.to_string())?;

    let file = File::create(out_path).map_err(|e| e.to_string())?;
    let mut writer = BufWriter::with_capacity(65536, file);
    write_wav_header(&mut writer, channels, sample_rate, bits_per_sample, is_float, 0)?;

    audio_client.Start().map_err(|e| e.to_string())?;

    let mut data_bytes: u64 = 0;
    let mut written_frames: u64 = 0;
    let mut silence_buf: Vec<u8> = Vec::new();
    let started_at = Instant::now();
    let frame_bytes = block_align.max(1) as usize;
    // In WASAPI loopback mode, Windows yields 0 packets whenever nothing is playing audio.
    // Pad silence frames when wall-clock time leads captured frames by >40ms so audio stays
    // locked to the video timeline and pause/resume segment concat always has a valid audio track.
    let silence_pad_threshold = (sample_rate as u64 / 25).max(1);

    let write_silence = |writer: &mut BufWriter<File>,
                         silence_buf: &mut Vec<u8>,
                         frames: u64,
                         data_bytes: &mut u64,
                         written_frames: &mut u64| {
        let mut remaining = (frames as usize).saturating_mul(frame_bytes);
        if remaining == 0 {
            return;
        }
        let chunk_sz = remaining.min(65536);
        if silence_buf.len() < chunk_sz {
            silence_buf.resize(chunk_sz, 0);
        }
        while remaining > 0 {
            let n = remaining.min(silence_buf.len());
            if writer.write_all(&silence_buf[..n]).is_err() {
                break;
            }
            *data_bytes += n as u64;
            remaining -= n;
        }
        *written_frames += frames;
    };

    while !stop_flag.load(Ordering::Relaxed) {
        let mut packet_len = capture_client.GetNextPacketSize().unwrap_or(0);
        if packet_len == 0 {
            if is_loopback {
                let expected_frames =
                    ((started_at.elapsed().as_secs_f64()) * (sample_rate as f64)) as u64;
                if expected_frames > written_frames.saturating_add(silence_pad_threshold) {
                    let gap = expected_frames - written_frames;
                    write_silence(
                        &mut writer,
                        &mut silence_buf,
                        gap,
                        &mut data_bytes,
                        &mut written_frames,
                    );
                }
            }
            thread::sleep(Duration::from_millis(8));
            continue;
        }

        while packet_len > 0 {
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut buf_flags = 0u32;

            if capture_client
                .GetBuffer(&mut data_ptr, &mut num_frames, &mut buf_flags, None, None)
                .is_err()
            {
                break;
            }

            let byte_count = (num_frames as usize) * frame_bytes;
            if byte_count > 0 {
                if (buf_flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null() {
                    if silence_buf.len() < byte_count {
                        silence_buf.resize(byte_count, 0);
                    }
                    let _ = writer.write_all(&silence_buf[..byte_count]);
                } else {
                    let slice = std::slice::from_raw_parts(data_ptr, byte_count);
                    let _ = writer.write_all(slice);
                }
                data_bytes += byte_count as u64;
                written_frames += num_frames as u64;
            }

            let _ = capture_client.ReleaseBuffer(num_frames);
            packet_len = capture_client.GetNextPacketSize().unwrap_or(0);
        }
    }

    if is_loopback {
        let expected_frames = ((started_at.elapsed().as_secs_f64()) * (sample_rate as f64)) as u64;
        if expected_frames > written_frames {
            write_silence(
                &mut writer,
                &mut silence_buf,
                expected_frames - written_frames,
                &mut data_bytes,
                &mut written_frames,
            );
        }
    }

    let _ = audio_client.Stop();
    writer.flush().map_err(|e| e.to_string())?;
    let mut file = writer.into_inner().map_err(|e| e.to_string())?;
    let capped_bytes = data_bytes.min(u32::MAX as u64 - 64) as u32;
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    write_wav_header(&mut file, channels, sample_rate, bits_per_sample, is_float, capped_bytes)?;
    let _ = file.flush();
    Ok(())
}

fn write_wav_header<W: Write>(
    w: &mut W,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    is_float: bool,
    data_size: u32,
) -> Result<(), String> {
    let format_tag: u16 = if is_float { 3 } else { 1 }; // IEEE float or PCM
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * (block_align as u32);
    let riff_size = 36u32.saturating_add(data_size);

    let mut hdr = [0u8; 44];
    hdr[0..4].copy_from_slice(b"RIFF");
    hdr[4..8].copy_from_slice(&riff_size.to_le_bytes());
    hdr[8..12].copy_from_slice(b"WAVE");
    hdr[12..16].copy_from_slice(b"fmt ");
    hdr[16..20].copy_from_slice(&16u32.to_le_bytes());
    hdr[20..22].copy_from_slice(&format_tag.to_le_bytes());
    hdr[22..24].copy_from_slice(&channels.to_le_bytes());
    hdr[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    hdr[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    hdr[32..34].copy_from_slice(&block_align.to_le_bytes());
    hdr[34..36].copy_from_slice(&bits_per_sample.to_le_bytes());
    hdr[36..40].copy_from_slice(b"data");
    hdr[40..44].copy_from_slice(&data_size.to_le_bytes());

    w.write_all(&hdr).map_err(|e| e.to_string())
}
