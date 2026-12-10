//! Local Whisper STT provider using whisper.cpp via whisper-rs.
//!
//! Processes audio through the app's VAD to detect speech boundaries,
//! then runs Whisper inference on each speech segment. Emits the same
//! [`TranscriptEvent`] types as the Deepgram provider.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Receiver;
use tokio::sync::mpsc;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

use crate::error::SttError;
use crate::provider::SttProvider;
use crate::types::{TranscriptEvent, Word};

/// Maximum audio buffer before force-flushing to inference (10 seconds at 16 kHz).
const MAX_BUFFER_SAMPLES: usize = 16_000 * 10;

/// Minimum speech duration worth transcribing (0.4s at 16 kHz).
/// Shorter segments are zero-padded to [`WHISPER_MIN_SAMPLES`] before inference.
const MIN_BUFFER_SAMPLES: usize = 6_400;

/// Minimum buffer length expected by whisper.cpp (1.0s at 16 kHz).
const WHISPER_MIN_SAMPLES: usize = 16_000;

/// Fixed frame size fed to VAD (64ms at 16 kHz) so frame-based VAD timings are
/// independent of the OS audio callback size (e.g. 170-sample `CoreAudio` callbacks).
const VAD_FRAME_SAMPLES: usize = 1024;

/// Convert i16 PCM samples to f32 in [-1.0, 1.0] range, padding to at least
/// [`WHISPER_MIN_SAMPLES`] so Whisper does not reject short utterances.
fn prepare_whisper_audio(samples: &[i16]) -> Vec<f32> {
    let mut audio_f32: Vec<f32> = samples.iter().map(|&s| f32::from(s) / 32768.0).collect();
    if audio_f32.len() < WHISPER_MIN_SAMPLES {
        audio_f32.resize(WHISPER_MIN_SAMPLES, 0.0);
    }
    audio_f32
}

/// Extract transcript text, words, and average confidence from Whisper state.
#[expect(clippy::cast_precision_loss, reason = "timestamps and word counts are small enough")]
fn extract_segments(state: &WhisperState) -> (String, Vec<Word>, f64) {
    let n_segments = state.full_n_segments();
    let mut full_text = String::new();
    let mut words = Vec::new();
    let mut total_confidence: f64 = 0.0;

    for i in 0..n_segments {
        let Some(segment) = state.get_segment(i) else { continue; };
        let text = segment.to_str_lossy().unwrap_or_default().to_string();
        let start_ts = segment.start_timestamp();
        let end_ts = segment.end_timestamp();

        let start_sec = start_ts as f64 / 100.0;
        let end_sec = end_ts as f64 / 100.0;
        let confidence = 0.9;

        let n_words = text.split_whitespace().count();
        if n_words > 0 {
            let duration_per_word = (end_sec - start_sec) / n_words as f64;
            for (j, word_text) in text.split_whitespace().enumerate() {
                let w_start = start_sec + (j as f64 * duration_per_word);
                let w_end = w_start + duration_per_word;
                words.push(Word {
                    text: word_text.to_lowercase(),
                    start: w_start,
                    end: w_end,
                    confidence,
                    punctuated_word: Some(word_text.to_string()),
                });
            }
        }

        full_text.push_str(&text);
        total_confidence += confidence;
    }

    let avg_confidence = if n_segments > 0 {
        total_confidence / f64::from(n_segments)
    } else {
        0.0
    };

    (full_text.trim().to_string(), words, avg_confidence)
}

/// Local Whisper STT provider.
pub struct WhisperProvider {
    model_path: PathBuf,
    language: Option<String>,
    n_threads: i32,
    cancelled: Arc<AtomicBool>,
}

impl WhisperProvider {
    /// Create a new Whisper provider.
    ///
    /// - `model_path`: path to a GGML model file
    /// - `language`: ISO language code (e.g. "en") or `None` for auto-detect
    /// - `n_threads`: number of CPU threads for inference
    pub fn new(model_path: PathBuf, language: Option<String>, n_threads: i32) -> Self {
        Self {
            model_path,
            language,
            n_threads: n_threads.max(1),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl std::fmt::Debug for WhisperProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WhisperProvider")
            .field("model_path", &self.model_path)
            .field("language", &self.language)
            .field("n_threads", &self.n_threads)
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl SttProvider for WhisperProvider {
    #[expect(clippy::too_many_lines, reason = "spawns two blocking tasks with setup; splitting would obscure the pipeline flow")]
    async fn start(
        &self,
        audio_rx: Receiver<Vec<i16>>,
        event_tx: mpsc::Sender<TranscriptEvent>,
    ) -> Result<(), SttError> {
        if !self.model_path.exists() {
            return Err(SttError::ModelNotFound(format!(
                "Whisper model not found: {}",
                self.model_path.display()
            )));
        }

        let _ = event_tx.send(TranscriptEvent::Connected).await;

        let model_path = self.model_path.clone();
        let language = self.language.clone();
        let n_threads = self.n_threads;
        let cancelled = self.cancelled.clone();

        let (inference_tx, mut inference_rx) = mpsc::channel::<Vec<i16>>(4);

        // ── Task 1: VAD + audio accumulation ─────────────────────────────
        let vad_cancelled = cancelled.clone();
        let vad_event_tx = event_tx.clone();
        let vad_handle = tokio::task::spawn_blocking(move || {
            use logos_audio::{AudioFrame, Vad, VadConfig, VadTransition};

            // Calibrated for 1024-sample (64ms) frames and quiet church/pulpit mics
            // whose RMS sits in 0.003-0.02 (matching the UI LevelMeter curve).
            let vad_config = VadConfig {
                silence_threshold: 0.0025,
                frame_threshold: 0.0015,
                min_voice_frames: 3,
                silence_frame_count: 12,
                max_utterance_frames: 156,
                ..VadConfig::default()
            };
            let mut vad = Vad::new(vad_config);
            let mut pending_samples: Vec<i16> = Vec::with_capacity(VAD_FRAME_SAMPLES * 2);
            let mut audio_buffer: Vec<i16> = Vec::new();
            let mut frames_seen: u64 = 0;

            let flush_buffer = |buf: &mut Vec<i16>| {
                if buf.len() >= MIN_BUFFER_SAMPLES {
                    let _ = inference_tx.blocking_send(std::mem::take(buf));
                } else {
                    buf.clear();
                }
            };

            let process_vad_frame = |chunk: Vec<i16>,
                                     vad: &mut Vad,
                                     audio_buffer: &mut Vec<i16>,
                                     frames_seen: &mut u64| {
                let frame = AudioFrame {
                    samples: chunk,
                    timestamp_ms: 0,
                };
                let result = vad.process(&frame);

                if let Some(transition) = result.transition {
                    match transition {
                        VadTransition::SpeechStarted => {
                            let _ = vad_event_tx.blocking_send(TranscriptEvent::SpeechStarted);
                        }
                        VadTransition::SpeechEnded => {
                            log::info!(
                                "[WHISPER] flush on SpeechEnded: audio_buffer={} samples ({:.1}s)",
                                audio_buffer.len(),
                                audio_buffer.len() as f64 / 16_000.0,
                            );
                            flush_buffer(audio_buffer);
                        }
                    }
                }

                for voiced_frame in result.frames {
                    audio_buffer.extend_from_slice(&voiced_frame.samples);
                    *frames_seen += 1;
                }

                if (*frames_seen).is_multiple_of(50) && !audio_buffer.is_empty() {
                    log::debug!(
                        "[WHISPER] audio_buffer={} samples ({:.1}s) frames_seen={frames_seen}",
                        audio_buffer.len(),
                        audio_buffer.len() as f64 / 16_000.0,
                    );
                }

                if audio_buffer.len() >= MAX_BUFFER_SAMPLES {
                    log::warn!(
                        "[WHISPER] flush on MAX_BUFFER ({} samples / {:.1}s) — VAD never closed",
                        audio_buffer.len(),
                        audio_buffer.len() as f64 / 16_000.0,
                    );
                    flush_buffer(audio_buffer);
                }
            };

            loop {
                if vad_cancelled.load(Ordering::SeqCst) {
                    if !pending_samples.is_empty() && !audio_buffer.is_empty() {
                        audio_buffer.extend_from_slice(&pending_samples);
                    }
                    flush_buffer(&mut audio_buffer);
                    break;
                }

                match audio_rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(samples) => {
                        pending_samples.extend_from_slice(&samples);
                        while pending_samples.len() >= VAD_FRAME_SAMPLES {
                            let chunk: Vec<i16> =
                                pending_samples.drain(..VAD_FRAME_SAMPLES).collect();
                            process_vad_frame(chunk, &mut vad, &mut audio_buffer, &mut frames_seen);
                        }
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                        if !pending_samples.is_empty() && !audio_buffer.is_empty() {
                            audio_buffer.extend_from_slice(&pending_samples);
                        }
                        flush_buffer(&mut audio_buffer);
                        break;
                    }
                }
            }
        });

        // ── Task 2: Whisper inference ────────────────────────────────────
        let inf_cancelled = cancelled.clone();
        let inf_event_tx = event_tx.clone();
        let inf_handle = tokio::task::spawn_blocking(move || {
            let ctx = match WhisperContext::new_with_params(
                &model_path,
                WhisperContextParameters::default(),
            ) {
                Ok(ctx) => ctx,
                Err(e) => {
                    log::error!("[Whisper] Failed to load model: {e}");
                    let _ = inf_event_tx.blocking_send(TranscriptEvent::Error(
                        format!("Failed to load Whisper model: {e}"),
                    ));
                    return;
                }
            };

            let mut state = match ctx.create_state() {
                Ok(s) => s,
                Err(e) => {
                    log::error!("[Whisper] Failed to create state: {e}");
                    let _ = inf_event_tx.blocking_send(TranscriptEvent::Error(
                        format!("Failed to create Whisper state: {e}"),
                    ));
                    return;
                }
            };

            log::info!("[Whisper] Model loaded, ready for inference");

            while let Some(audio_i16) = inference_rx.blocking_recv() {
                if inf_cancelled.load(Ordering::SeqCst) {
                    break;
                }

                let audio_f32 = prepare_whisper_audio(&audio_i16);

                let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
                params.set_language(Some(
                    language.as_deref().unwrap_or("en"),
                ));
                params.set_n_threads(n_threads);
                params.set_print_progress(false);
                params.set_print_special(false);
                params.set_print_realtime(false);
                params.set_single_segment(false);
                params.set_token_timestamps(false);
                params.set_no_speech_thold(0.6);
                params.set_suppress_blank(true);
                params.set_suppress_nst(true);

                let start = std::time::Instant::now();
                if let Err(e) = state.full(params, &audio_f32) {
                    log::error!("[Whisper] Inference error: {e}");
                    let _ = inf_event_tx.blocking_send(TranscriptEvent::Error(
                        format!("Whisper inference error: {e}"),
                    ));
                    continue;
                }
                let elapsed = start.elapsed();

                let (text, words, confidence) = extract_segments(&state);

                #[expect(clippy::cast_precision_loss, reason = "audio sample count fits in f64")]
                let audio_duration_s = audio_i16.len() as f64 / 16_000.0;
                log::info!(
                    "[Whisper] Transcribed {audio_duration_s:.1}s audio in {elapsed:.1?}: \"{text}\""
                );

                if !text.is_empty() {
                    let _ = inf_event_tx.blocking_send(TranscriptEvent::Final {
                        transcript: text,
                        words,
                        confidence,
                        speech_final: true,
                    });
                }

                let _ = inf_event_tx.blocking_send(TranscriptEvent::UtteranceEnd);
            }

            log::info!("[Whisper] Inference task exiting");
        });

        let _ = tokio::join!(vad_handle, inf_handle);
        let _ = event_tx.send(TranscriptEvent::Disconnected).await;

        Ok(())
    }

    fn stop(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    fn name(&self) -> &'static str {
        "whisper"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_whisper_audio_pads_short_utterances_to_one_second() {
        let short = vec![16_384i16; 8_000];
        let prepared = prepare_whisper_audio(&short);
        assert_eq!(prepared.len(), WHISPER_MIN_SAMPLES);
        assert!((prepared[0] - 0.5).abs() < 1e-4);
        assert!((prepared[7_999] - 0.5).abs() < 1e-4);
        assert_eq!(prepared[8_000], 0.0);
        assert_eq!(prepared[WHISPER_MIN_SAMPLES - 1], 0.0);
    }
}
