use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use crossbeam_channel::Sender;

use crate::error::AudioError;
use crate::types::{AudioConfig, AudioFrame};

/// Holds a live audio capture stream.
/// Dropping this struct (or calling `stop`) will end the capture.
pub struct AudioCapture {
    stream: Stream,
}

impl std::fmt::Debug for AudioCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioCapture").finish_non_exhaustive()
    }
}

impl AudioCapture {
    /// Stop the audio capture, consuming the struct.
    pub fn stop(self) {
        drop(self.stream);
    }
}

/// Start capturing audio from the given device (or default) and send frames
/// through the provided crossbeam sender.
///
/// Audio is converted to mono 16-bit PCM at 16 kHz, with the specified gain
/// applied.
///
/// `device_lost` is an out-parameter the caller passes in: it is set to `true`
/// when cpal's stream-error callback fires (typically because the OS device
/// vanished). The caller's watchdog loop polls this to know when to drop the
/// `AudioCapture` and rebuild it once the device returns.
///
/// When `config.device_id` names a device that isn't currently enumerable,
/// this returns `AudioError::DeviceNotFound` rather than silently falling back
/// to the system default — the watchdog should retry instead of switching to
/// the laptop mic. With `device_id` unset (`None` or empty) the system default
/// is used as before.
#[expect(clippy::too_many_lines, reason = "audio setup is inherently sequential with many format branches")]
#[expect(clippy::needless_pass_by_value, reason = "config fields are read and sender is cloned into closures")]
pub fn start(
    config: AudioConfig,
    sender: Sender<AudioFrame>,
    device_lost: Arc<AtomicBool>,
) -> Result<AudioCapture, AudioError> {
    let host = cpal::default_host();

    // Select the device
    log::info!("[AUDIO] Requested device_id: {:?}", &config.device_id);

    let device = match &config.device_id {
        Some(id) if !id.is_empty() => {
            let mut found = None;
            let input_devices = host
                .input_devices()
                .map_err(|e| AudioError::StreamError(format!("Failed to enumerate devices: {e}")))?;
            for d in input_devices {
                if let Ok(name) = d.name() {
                    log::info!("[AUDIO]   Available device: '{name}'");
                    if name == *id {
                        log::info!("[AUDIO]   ✓ MATCH: '{name}'");
                        found = Some(d);
                        break;
                    }
                }
            }
            if let Some(d) = found {
                log::info!("[AUDIO] Using requested device: '{id}'");
                d
            } else {
                log::warn!("[AUDIO] Device '{id}' not currently available — caller should wait or change selection.");
                return Err(AudioError::DeviceNotFound(id.clone()));
            }
        }
        _ => {
            let d = host
                .default_input_device()
                .ok_or(AudioError::NoInputDevices)?;
            log::info!("[AUDIO] Using default device: '{}'", &d.name().unwrap_or_default());
            d
        }
    };

    let supported_config = device
        .default_input_config()
        .map_err(|e| AudioError::StreamError(format!("Failed to get default input config: {e}")))?;

    let source_sample_rate = supported_config.sample_rate().0;
    let source_channels = supported_config.channels() as usize;
    let sample_format = supported_config.sample_format();

    let target_sample_rate: u32 = 16_000;
    let gain = config.gain;

    let stream_config: StreamConfig = supported_config.into();

    // Build a fresh err callback per match arm. cpal takes the callback by
    // value, and our closure captures `Arc<AtomicBool>` so each arm needs
    // its own clone.
    let make_err_fn = || {
        let device_lost = device_lost.clone();
        move |err: cpal::StreamError| {
            log::error!("Audio stream error: {err}");
            device_lost.store(true, Ordering::SeqCst);
        }
    };

    let stream = match sample_format {
        SampleFormat::I16 => {
            let sender = sender.clone();
            device.build_input_stream(
                &stream_config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    process_and_send(
                        data,
                        source_channels,
                        source_sample_rate,
                        target_sample_rate,
                        gain,
                        &sender,
                    );
                },
                make_err_fn(),
                None,
            )
        }
        SampleFormat::F32 => {
            let sender = sender.clone();
            device.build_input_stream(
                &stream_config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    // Convert f32 -> i16
                    #[expect(clippy::cast_possible_truncation, reason = "clamped f32 to i16 range is intentional for audio conversion")]
                    let i16_data: Vec<i16> = data
                        .iter()
                        .map(|&s| {
                            let clamped = s.clamp(-1.0, 1.0);
                            (clamped * f32::from(i16::MAX)) as i16
                        })
                        .collect();
                    process_and_send(
                        &i16_data,
                        source_channels,
                        source_sample_rate,
                        target_sample_rate,
                        gain,
                        &sender,
                    );
                },
                make_err_fn(),
                None,
            )
        }
        SampleFormat::U16 => {
            let sender = sender.clone();
            device.build_input_stream(
                &stream_config,
                move |data: &[u16], _: &cpal::InputCallbackInfo| {
                    // Convert u16 -> i16 (u16 midpoint is 32768)
                    #[expect(clippy::cast_possible_truncation, reason = "u16-to-i16 offset conversion is intentional for audio")]
                    let i16_data: Vec<i16> = data
                        .iter()
                        .map(|&s| (i32::from(s) - 32768) as i16)
                        .collect();
                    process_and_send(
                        &i16_data,
                        source_channels,
                        source_sample_rate,
                        target_sample_rate,
                        gain,
                        &sender,
                    );
                },
                make_err_fn(),
                None,
            )
        }
        _ => {
            return Err(AudioError::StreamError(format!(
                "Unsupported sample format: {sample_format:?}"
            )));
        }
    }
    .map_err(|e| AudioError::StreamError(format!("Failed to build input stream: {e}")))?;

    stream
        .play()
        .map_err(|e| AudioError::StreamError(format!("Failed to start stream: {e}")))?;

    Ok(AudioCapture { stream })
}

/// Downmix interleaved multi-channel PCM samples to mono without attenuating
/// single active channels on multi-channel interfaces or cancelling phase-inverted
/// balanced inputs.
#[expect(clippy::cast_possible_truncation, reason = "audio sample conversions are intentionally truncating")]
fn downmix_to_mono(samples: &[i16], source_channels: usize) -> Vec<i16> {
    if source_channels <= 1 {
        return samples.to_vec();
    }

    let frame_count = samples.len() / source_channels;
    if frame_count == 0 {
        return Vec::new();
    }

    let mut channel_energy = vec![0.0f64; source_channels];
    for frame in samples.chunks_exact(source_channels) {
        for (ch, &sample) in frame.iter().enumerate() {
            let s = f64::from(sample);
            channel_energy[ch] += s * s;
        }
    }

    let mut best_ch = 0;
    let mut max_energy = 0.0f64;
    for (ch, &e) in channel_energy.iter().enumerate() {
        if e > max_energy {
            max_energy = e;
            best_ch = ch;
        }
    }

    if max_energy == 0.0 {
        return vec![0; frame_count];
    }

    // Only average channels that actually carry signal (>= 5% of peak channel energy)
    // so an 8- or 16-channel mixer with one mic connected keeps full gain.
    let active_floor = max_energy * 0.05;
    let active_channels: Vec<usize> = channel_energy
        .iter()
        .enumerate()
        .filter_map(|(ch, &e)| (e >= active_floor).then_some(ch))
        .collect();
    let active_count = i32::try_from(active_channels.len().max(1)).unwrap_or(i32::MAX);

    let mut mono = Vec::with_capacity(frame_count);
    let mut mixed_energy = 0.0f64;
    for frame in samples.chunks_exact(source_channels) {
        let sum: i32 = active_channels.iter().map(|&ch| i32::from(frame[ch])).sum();
        let avg = (sum / active_count) as i16;
        let f = f64::from(avg);
        mixed_energy += f * f;
        mono.push(avg);
    }

    // Guard against phase cancellation (e.g. balanced mono wired into stereo L/R):
    // if averaging active channels loses >75% of the peak channel energy, take the
    // loudest channel directly.
    if active_channels.len() > 1 && mixed_energy < max_energy * 0.25 {
        return samples
            .chunks_exact(source_channels)
            .map(|frame| frame[best_ch])
            .collect();
    }

    mono
}

/// Downmix to mono, apply gain, resample to target rate, and send as `AudioFrame`.
#[expect(clippy::cast_possible_truncation, reason = "audio sample conversions are intentionally truncating")]
fn process_and_send(
    samples: &[i16],
    source_channels: usize,
    source_rate: u32,
    target_rate: u32,
    gain: f32,
    sender: &Sender<AudioFrame>,
) {
    if samples.is_empty() {
        return;
    }

    // Step 1: Downmix to mono
    let mono = downmix_to_mono(samples, source_channels);

    // Step 2: Apply gain
    let gained: Vec<i16> = mono
        .iter()
        .map(|&s| {
            let amplified = (f32::from(s) * gain) as i32;
            amplified.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
        })
        .collect();

    // Step 3: Resample to target rate (simple linear interpolation)
    let resampled = if source_rate == target_rate {
        gained
    } else {
        resample(&gained, source_rate, target_rate)
    };

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let frame = AudioFrame {
        samples: resampled,
        timestamp_ms,
    };

    // Best-effort send; if the receiver is gone, just drop the frame.
    let _ = sender.try_send(frame);
}

/// Simple linear-interpolation resampler.
#[expect(clippy::cast_possible_truncation, reason = "resampling math intentionally truncates to i16/usize")]
#[expect(clippy::cast_precision_loss, reason = "sample indices and rates fit comfortably in f64")]
#[expect(clippy::cast_sign_loss, reason = "output_len is always non-negative")]
fn resample(input: &[i16], from_rate: u32, to_rate: u32) -> Vec<i16> {
    if input.is_empty() {
        return Vec::new();
    }

    let ratio = f64::from(from_rate) / f64::from(to_rate);
    let output_len = ((input.len() as f64) / ratio).ceil() as usize;
    let mut output = Vec::with_capacity(output_len);

    for i in 0..output_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos as usize;
        let frac = src_pos - idx as f64;

        let sample = if idx + 1 < input.len() {
            let a = f64::from(input[idx]);
            let b = f64::from(input[idx + 1]);
            (a + (b - a) * frac) as i16
        } else {
            input[input.len() - 1]
        };

        output.push(sample);
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_preserves_single_active_channel_on_multichannel_interface() {
        // 8-channel mixer frame with signal only on channel 0
        let mut samples = Vec::new();
        for i in 0..16 {
            let val = ((i % 4) as i16 + 1) * 1000;
            samples.push(val);
            samples.extend_from_slice(&[0; 7]);
        }

        let mono = downmix_to_mono(&samples, 8);
        assert_eq!(mono.len(), 16);
        assert_eq!(mono[0], 1000);
        assert_eq!(mono[1], 2000);
    }

    #[test]
    fn downmix_averages_normal_stereo() {
        let samples = vec![1000, 2000, 3000, 4000];
        let mono = downmix_to_mono(&samples, 2);
        assert_eq!(mono, vec![1500, 3500]);
    }

    #[test]
    fn downmix_recovers_phase_inverted_stereo() {
        // Balanced mono wired as L = +signal, R = -signal
        let samples = vec![4000, -4000, -2000, 2000];
        let mono = downmix_to_mono(&samples, 2);
        assert_eq!(mono, vec![4000, -2000]);
    }
}
