use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use libloading::{Library, Symbol};
use serde::{Deserialize, Serialize};
use thiserror::Error;

type NdiSendInstance = *mut c_void;
type NdiInitializeFn = unsafe extern "C" fn() -> bool;
type NdiDestroyFn = unsafe extern "C" fn();
type NdiVersionFn = unsafe extern "C" fn() -> *const c_char;
type NdiSendCreateFn = unsafe extern "C" fn(*const NdiSendCreate) -> NdiSendInstance;
type NdiSendDestroyFn = unsafe extern "C" fn(NdiSendInstance);
type NdiSendVideoV2Fn = unsafe extern "C" fn(NdiSendInstance, *const NdiVideoFrameV2);
type NdiSendGetNoConnectionsFn = unsafe extern "C" fn(NdiSendInstance, u32) -> c_int;
type NdiSendGetSourceNameFn = unsafe extern "C" fn(NdiSendInstance) -> *const NdiSource;

#[repr(C)]
struct NdiSendCreate {
    p_ndi_name: *const c_char,
    p_groups: *const c_char,
    clock_video: bool,
    clock_audio: bool,
}

#[repr(C)]
struct NdiSource {
    p_ndi_name: *const c_char,
    p_url_address: *const c_char,
}

#[repr(C)]
struct NdiVideoFrameV2 {
    xres: i32,
    yres: i32,
    fourcc: u32,
    frame_rate_n: i32,
    frame_rate_d: i32,
    picture_aspect_ratio: f32,
    frame_format_type: i32,
    timecode: i64,
    p_data: *mut u8,
    line_stride_in_bytes: i32,
    p_metadata: *const c_char,
    timestamp: i64,
}

/// Request payload to start an NDI sender session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NdiStartRequest {
    pub source_name: String,
    pub resolution: NdiResolution,
    pub frame_rate: NdiFrameRate,
    pub alpha_mode: NdiAlphaMode,
}

/// Supported NDI output resolutions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NdiResolution {
    R720p,
    R1080p,
    R4k,
}

impl NdiResolution {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::R720p => (1280, 720),
            Self::R1080p => (1920, 1080),
            Self::R4k => (3840, 2160),
        }
    }
}

/// Supported NDI output frame rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NdiFrameRate {
    Fps24,
    Fps30,
    Fps60,
}

impl NdiFrameRate {
    pub fn fps(self) -> u32 {
        match self {
            Self::Fps24 => 24,
            Self::Fps30 => 30,
            Self::Fps60 => 60,
        }
    }
}

/// Alpha channel handling mode for NDI output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NdiAlphaMode {
    NoneOpaque,
    StraightAlpha,
    PremultipliedAlpha,
}

/// Static configuration & identity metadata of an active NDI session.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NdiSessionInfo {
    pub source_name: String,
    pub ndi_full_name: String,
    pub sdk_version: String,
    pub resolution: NdiResolution,
    pub frame_rate: NdiFrameRate,
    pub alpha_mode: NdiAlphaMode,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// Live status snapshot of an active NDI session including real SDK telemetry.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NdiSessionStatus {
    pub active: bool,
    pub source_name: String,
    pub ndi_full_name: String,
    pub sdk_version: String,
    pub resolution: NdiResolution,
    pub frame_rate: NdiFrameRate,
    pub alpha_mode: NdiAlphaMode,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub frames_sent: u64,
    pub connections: i32,
}

/// Result of checking whether the native NDI SDK library can be loaded.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NdiAvailability {
    pub available: bool,
    pub sdk_version: Option<String>,
    pub library_path: Option<String>,
    pub error: Option<String>,
}

/// Errors produced by the NDI runtime.
#[non_exhaustive]
#[derive(Debug, Clone, Error)]
pub enum NdiError {
    #[error("NDI source name must not be empty")]
    EmptySourceName,
    #[error("unable to locate NDI library (checked: {0}). Run `bun run download:ndi-sdk` or install NDI Runtime.")]
    LibraryNotFound(String),
    #[error("failed to load NDI library: {0}")]
    LibraryLoad(String),
    #[error("failed to load symbol {symbol}: {message}")]
    SymbolLoad {
        symbol: &'static str,
        message: String,
    },
    #[error("NDI initialization failed")]
    InitializeFailed,
    #[error("failed to create NDI sender instance")]
    SenderCreateFailed,
    #[error("NDI session is not active")]
    SessionNotActive,
    #[error("frame dimensions do not match active NDI settings ({expected_width}x{expected_height})")]
    FrameDimensionsMismatch {
        expected_width: u32,
        expected_height: u32,
    },
    #[error("frame buffer size is invalid for dimensions {width}x{height}")]
    InvalidFrameBufferSize { width: u32, height: u32 },
    #[error("failed to spawn NDI sender thread: {0}")]
    ThreadSpawn(String),
}

/// Process-wide loaded NDI dynamic library and function pointers.
/// Kept alive for the lifetime of the process so multiple sessions share one
/// `NDIlib_initialize()` and stopping one session never tears down another.
struct NdiLibrary {
    _library: Library,
    library_path: PathBuf,
    sdk_version: String,
    send_create: NdiSendCreateFn,
    send_destroy: NdiSendDestroyFn,
    send_video: NdiSendVideoV2Fn,
    send_get_no_connections: Option<NdiSendGetNoConnectionsFn>,
    send_get_source_name: Option<NdiSendGetSourceNameFn>,
    _ndi_destroy: NdiDestroyFn,
}

// SAFETY: NDI SDK functions are thread-safe to invoke across threads (with
// individual sender instances owned by a single sender thread).
unsafe impl Send for NdiLibrary {}
unsafe impl Sync for NdiLibrary {}

static GLOBAL_NDI_LIB: OnceLock<Result<Arc<NdiLibrary>, NdiError>> = OnceLock::new();

fn get_ndi_library() -> Result<Arc<NdiLibrary>, NdiError> {
    GLOBAL_NDI_LIB
        .get_or_init(|| {
            let library_path = resolve_library_path()?;
            // SAFETY: library_path was validated to exist on disk.
            let library = unsafe { Library::new(&library_path) }
                .map_err(|e| NdiError::LibraryLoad(format!("{}: {e}", library_path.display())))?;

            let initialize_fn = *load_symbol::<NdiInitializeFn>(
                &library,
                b"NDIlib_initialize\0",
                "NDIlib_initialize",
            )?;
            let ndi_destroy_fn = *load_symbol::<NdiDestroyFn>(
                &library,
                b"NDIlib_destroy\0",
                "NDIlib_destroy",
            )?;
            let send_create_fn = *load_symbol::<NdiSendCreateFn>(
                &library,
                b"NDIlib_send_create\0",
                "NDIlib_send_create",
            )?;
            let send_destroy_fn = *load_symbol::<NdiSendDestroyFn>(
                &library,
                b"NDIlib_send_destroy\0",
                "NDIlib_send_destroy",
            )?;
            let send_video_fn = *load_symbol::<NdiSendVideoV2Fn>(
                &library,
                b"NDIlib_send_send_video_v2\0",
                "NDIlib_send_send_video_v2",
            )?;

            let version_fn =
                load_symbol::<NdiVersionFn>(&library, b"NDIlib_version\0", "NDIlib_version")
                    .ok()
                    .map(|s| *s);
            let send_get_no_connections = load_symbol::<NdiSendGetNoConnectionsFn>(
                &library,
                b"NDIlib_send_get_no_connections\0",
                "NDIlib_send_get_no_connections",
            )
            .ok()
            .map(|s| *s);
            let send_get_source_name = load_symbol::<NdiSendGetSourceNameFn>(
                &library,
                b"NDIlib_send_get_source_name\0",
                "NDIlib_send_get_source_name",
            )
            .ok()
            .map(|s| *s);

            // SAFETY: initialize_fn is a valid function pointer loaded from libndi.
            if !unsafe { initialize_fn() } {
                return Err(NdiError::InitializeFailed);
            }

            let sdk_version = version_fn
                .and_then(|f| {
                    // SAFETY: NDIlib_version returns a static NUL-terminated UTF-8 string.
                    let ptr = unsafe { f() };
                    if ptr.is_null() {
                        None
                    } else {
                        Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
                    }
                })
                .unwrap_or_else(|| "NDI SDK".to_string());

            log::info!(
                "NDI: initialized '{}' from {}",
                sdk_version,
                library_path.display()
            );

            Ok(Arc::new(NdiLibrary {
                _library: library,
                library_path,
                sdk_version,
                send_create: send_create_fn,
                send_destroy: send_destroy_fn,
                send_video: send_video_fn,
                send_get_no_connections,
                send_get_source_name,
                _ndi_destroy: ndi_destroy_fn,
            }))
        })
        .clone()
}

/// Probe whether the native NDI SDK library is available and initializes cleanly.
pub fn check_availability() -> NdiAvailability {
    match get_ndi_library() {
        Ok(lib) => NdiAvailability {
            available: true,
            sdk_version: Some(lib.sdk_version.clone()),
            library_path: Some(lib.library_path.display().to_string()),
            error: None,
        },
        Err(err) => NdiAvailability {
            available: false,
            sdk_version: None,
            library_path: None,
            error: Some(err.to_string()),
        },
    }
}

/// Manages one or more concurrent NDI sender sessions keyed by output ID (e.g. `"main"`, `"alt"`).
#[derive(Default)]
pub struct NdiRuntime {
    sessions: std::collections::HashMap<String, ActiveNdiSession>,
}

impl std::fmt::Debug for NdiRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NdiRuntime")
            .field("active_sessions", &self.sessions.len())
            .finish()
    }
}

impl NdiRuntime {
    /// Check if a specific session is active.
    pub fn is_active(&self, session_id: &str) -> bool {
        self.sessions.contains_key(session_id)
    }

    /// Check if any session is active.
    pub fn any_active(&self) -> bool {
        !self.sessions.is_empty()
    }

    /// Start (or restart) an NDI sender session for `session_id`.
    pub fn start(
        &mut self,
        session_id: String,
        request: NdiStartRequest,
    ) -> Result<NdiSessionInfo, NdiError> {
        if let Some(existing) = self.sessions.remove(&session_id) {
            log::info!("NDI[{session_id}]: shutting down existing session before restart");
            drop(existing);
        }

        log::info!(
            "NDI[{session_id}]: starting session '{}' ({:?}, {:?}, {:?})",
            request.source_name,
            request.resolution,
            request.frame_rate,
            request.alpha_mode
        );
        let session = ActiveNdiSession::create(&session_id, request)?;
        let info = session.info.clone();
        log::info!(
            "NDI[{session_id}]: session active as '{}' — {}x{} @ {}fps ({})",
            info.ndi_full_name,
            info.width,
            info.height,
            info.fps,
            info.sdk_version
        );
        self.sessions.insert(session_id, session);
        Ok(info)
    }

    /// Stop an active NDI session if running.
    pub fn stop(&mut self, session_id: &str) {
        if let Some(existing) = self.sessions.remove(session_id) {
            log::info!("NDI[{session_id}]: stopping session");
            drop(existing);
        }
    }

    /// Stop all active NDI sessions.
    pub fn stop_all(&mut self) {
        for (id, _session) in self.sessions.drain() {
            log::info!("NDI[{id}]: stopping session");
        }
    }

    /// Return static metadata for an active session.
    pub fn current_info(&self, session_id: &str) -> Option<NdiSessionInfo> {
        self.sessions.get(session_id).map(|s| s.info.clone())
    }

    /// Return live status (including frames sent and connected receiver count) for an active session.
    pub fn current_status(&self, session_id: &str) -> Option<NdiSessionStatus> {
        self.sessions.get(session_id).map(ActiveNdiSession::status)
    }

    /// Submit a new RGBA frame to an active NDI session.
    pub fn send_frame_rgba(
        &mut self,
        session_id: &str,
        width: u32,
        height: u32,
        rgba_data: &[u8],
    ) -> Result<(), NdiError> {
        let session = self
            .sessions
            .get_mut(session_id)
            .ok_or(NdiError::SessionNotActive)?;
        session.update_frame_rgba(width, height, rgba_data)
    }
}

struct SharedFrameState {
    bgra_buffer: Vec<u8>,
    generation: u64,
}

struct SenderHandle(NdiSendInstance);

// SAFETY: Ownership of the NDI sender instance is moved exclusively into the
// single dedicated sender thread.
unsafe impl Send for SenderHandle {}

struct ActiveNdiSession {
    info: NdiSessionInfo,
    shared: Arc<(Mutex<SharedFrameState>, Condvar)>,
    stop_flag: Arc<AtomicBool>,
    frames_sent: Arc<AtomicU64>,
    connections: Arc<AtomicI32>,
    worker: Option<JoinHandle<()>>,
}

impl ActiveNdiSession {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "request fields are destructured and moved into the session"
    )]
    fn create(session_id: &str, request: NdiStartRequest) -> Result<Self, NdiError> {
        let source_name = request.source_name.trim().to_string();
        if source_name.is_empty() {
            return Err(NdiError::EmptySourceName);
        }

        let library = get_ndi_library()?;
        let name = CString::new(source_name.clone()).map_err(|_| NdiError::EmptySourceName)?;
        let create = NdiSendCreate {
            p_ndi_name: name.as_ptr(),
            p_groups: std::ptr::null(),
            clock_video: false,
            clock_audio: false,
        };

        // SAFETY: send_create is a valid function pointer from libndi. `name` lives for the call.
        let sender = unsafe { (library.send_create)(std::ptr::from_ref(&create)) };
        if sender.is_null() {
            return Err(NdiError::SenderCreateFailed);
        }

        let ndi_full_name = library
            .send_get_source_name
            .and_then(|f| {
                // SAFETY: `sender` is valid and pointer remains valid until `NDIlib_send_destroy`.
                let src = unsafe { f(sender) };
                if src.is_null() {
                    return None;
                }
                let name_ptr = unsafe { (*src).p_ndi_name };
                if name_ptr.is_null() {
                    return None;
                }
                Some(unsafe { CStr::from_ptr(name_ptr) }.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| source_name.clone());

        let (width, height) = request.resolution.dimensions();
        let fps = request.frame_rate.fps();
        let buffer_len = (width * height * 4) as usize;

        // Start with an initial clean frame (opaque black or transparent depending on alpha mode).
        let mut initial_bgra = vec![0u8; buffer_len];
        if request.alpha_mode == NdiAlphaMode::NoneOpaque {
            for px in initial_bgra.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }

        let info = NdiSessionInfo {
            source_name,
            ndi_full_name,
            sdk_version: library.sdk_version.clone(),
            resolution: request.resolution,
            frame_rate: request.frame_rate,
            alpha_mode: request.alpha_mode,
            width,
            height,
            fps,
        };

        let shared = Arc::new((
            Mutex::new(SharedFrameState {
                bgra_buffer: initial_bgra,
                generation: 1,
            }),
            Condvar::new(),
        ));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let frames_sent = Arc::new(AtomicU64::new(0));
        let connections = Arc::new(AtomicI32::new(0));

        let sender_handle = SenderHandle(sender);
        let thread_shared = Arc::clone(&shared);
        let thread_stop = Arc::clone(&stop_flag);
        let thread_frames = Arc::clone(&frames_sent);
        let thread_conns = Arc::clone(&connections);
        let thread_info = info.clone();
        let thread_session_id = session_id.to_string();

        let thread_library = Arc::clone(&library);
        let worker = thread::Builder::new()
            .name(format!("ndi-sender-{session_id}"))
            .spawn(move || {
                run_sender_loop(
                    &thread_session_id,
                    &thread_library,
                    sender_handle,
                    &thread_info,
                    &thread_shared,
                    &thread_stop,
                    &thread_frames,
                    &thread_conns,
                );
            })
            .map_err(|e| {
                // SAFETY: thread failed to spawn so we must destroy the sender here.
                unsafe { (library.send_destroy)(sender) };
                NdiError::ThreadSpawn(e.to_string())
            })?;

        Ok(Self {
            info,
            shared,
            stop_flag,
            frames_sent,
            connections,
            worker: Some(worker),
        })
    }

    fn status(&self) -> NdiSessionStatus {
        NdiSessionStatus {
            active: true,
            source_name: self.info.source_name.clone(),
            ndi_full_name: self.info.ndi_full_name.clone(),
            sdk_version: self.info.sdk_version.clone(),
            resolution: self.info.resolution,
            frame_rate: self.info.frame_rate,
            alpha_mode: self.info.alpha_mode,
            width: self.info.width,
            height: self.info.height,
            fps: self.info.fps,
            frames_sent: self.frames_sent.load(Ordering::Relaxed),
            connections: self.connections.load(Ordering::Relaxed),
        }
    }

    fn update_frame_rgba(
        &self,
        width: u32,
        height: u32,
        rgba_data: &[u8],
    ) -> Result<(), NdiError> {
        if width != self.info.width || height != self.info.height {
            return Err(NdiError::FrameDimensionsMismatch {
                expected_width: self.info.width,
                expected_height: self.info.height,
            });
        }

        let expected = (width * height * 4) as usize;
        if rgba_data.len() != expected {
            return Err(NdiError::InvalidFrameBufferSize { width, height });
        }

        let (lock, cvar) = &*self.shared;
        let mut state = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.bgra_buffer.len() != expected {
            state.bgra_buffer.resize(expected, 0);
        }

        convert_rgba_to_bgra(rgba_data, &mut state.bgra_buffer, self.info.alpha_mode);
        state.generation = state.generation.wrapping_add(1);
        cvar.notify_one();
        Ok(())
    }
}

impl Drop for ActiveNdiSession {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let (_, cvar) = &*self.shared;
        cvar.notify_all();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn convert_rgba_to_bgra(rgba: &[u8], bgra: &mut [u8], alpha_mode: NdiAlphaMode) {
    let src_pixels = rgba.as_chunks::<4>().0;
    let dst_pixels = bgra.as_chunks_mut::<4>().0;
    match alpha_mode {
        NdiAlphaMode::NoneOpaque => {
            for (src, dst) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
        }
        NdiAlphaMode::StraightAlpha => {
            for (src, dst) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }
        }
        NdiAlphaMode::PremultipliedAlpha => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "(u16(c) * u16(a) + 127) / 255 is strictly in 0..=255"
            )]
            for (src, dst) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
                let a = u16::from(src[3]);
                dst[0] = ((u16::from(src[2]) * a + 127) / 255) as u8;
                dst[1] = ((u16::from(src[1]) * a + 127) / 255) as u8;
                dst[2] = ((u16::from(src[0]) * a + 127) / 255) as u8;
                dst[3] = src[3];
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "dedicated sender thread receives shared synchronization primitives"
)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "SenderHandle ownership transfers into the sender thread to guarantee exclusive access"
)]
#[expect(
    clippy::too_many_lines,
    reason = "sender loop keeps condvar wait, keepalive, and FFI frame submission together cleanly"
)]
fn run_sender_loop(
    session_id: &str,
    library: &NdiLibrary,
    sender_handle: SenderHandle,
    info: &NdiSessionInfo,
    shared: &Arc<(Mutex<SharedFrameState>, Condvar)>,
    stop_flag: &Arc<AtomicBool>,
    frames_sent: &Arc<AtomicU64>,
    connections: &Arc<AtomicI32>,
) {
    let sender = sender_handle.0;
    let fourcc = match info.alpha_mode {
        NdiAlphaMode::NoneOpaque => u32::from_le_bytes(*b"BGRX"),
        NdiAlphaMode::StraightAlpha | NdiAlphaMode::PremultipliedAlpha => {
            u32::from_le_bytes(*b"BGRA")
        }
    };

    let mut local_bgra = vec![0u8; (info.width * info.height * 4) as usize];
    let mut last_generation = 0u64;
    let mut burst_remaining = 0u8;
    let mut prev_connections = 0i32;
    let mut last_send: Option<Instant> = None;

    // Poll receivers & keepalive every 500ms; burst frames every 80ms after updates/new receivers.
    let keepalive_interval = Duration::from_millis(500);
    let burst_interval = Duration::from_millis(80);

    while !stop_flag.load(Ordering::Acquire) {
        // Check live receiver count so newly attached OBS / Studio Monitor gets an instant frame.
        let current_conns = library.send_get_no_connections.map_or(0, |f| {
            // SAFETY: `sender` is exclusively owned by this thread and valid.
            unsafe { f(sender, 0) }
        });
        connections.store(current_conns, Ordering::Relaxed);
        if current_conns > prev_connections {
            log::info!("NDI[{session_id}]: receiver connected (total={current_conns})");
            burst_remaining = burst_remaining.max(3);
        } else if current_conns < prev_connections {
            log::info!("NDI[{session_id}]: receiver disconnected (total={current_conns})");
        }
        prev_connections = current_conns;

        let elapsed = last_send.map_or(Duration::MAX, |t| t.elapsed());
        let mut should_send = false;
        {
            let (lock, cvar) = &**shared;
            let mut state = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            if state.generation != last_generation {
                local_bgra.copy_from_slice(&state.bgra_buffer);
                last_generation = state.generation;
                burst_remaining = 3;
                should_send = true;
            } else if (burst_remaining > 0 && elapsed >= burst_interval)
                || elapsed >= keepalive_interval
            {
                should_send = true;
            } else {
                let wait_dur = if burst_remaining > 0 {
                    burst_interval.saturating_sub(elapsed)
                } else {
                    Duration::from_millis(200)
                };
                let (new_state, _) = cvar
                    .wait_timeout(state, wait_dur)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state = new_state;
                if state.generation != last_generation {
                    local_bgra.copy_from_slice(&state.bgra_buffer);
                    last_generation = state.generation;
                    burst_remaining = 3;
                    should_send = true;
                }
            }
        }

        if stop_flag.load(Ordering::Acquire) {
            break;
        }

        if should_send {
            #[expect(
                clippy::cast_possible_wrap,
                reason = "NDI FFI requires i32 for dimensions/rates that are always positive and small"
            )]
            #[expect(
                clippy::cast_precision_loss,
                reason = "NDI FFI requires f32 aspect ratio; u32 dimensions fit in f32 without loss"
            )]
            let frame = NdiVideoFrameV2 {
                xres: info.width as i32,
                yres: info.height as i32,
                fourcc,
                frame_rate_n: (info.fps * 1000) as i32,
                frame_rate_d: 1000,
                picture_aspect_ratio: (info.width as f32) / (info.height as f32),
                frame_format_type: 1, // NDIlib_frame_format_type_progressive
                timecode: i64::MAX,   // NDIlib_send_timecode_synthesize
                p_data: local_bgra.as_mut_ptr(),
                line_stride_in_bytes: (info.width * 4) as i32,
                p_metadata: std::ptr::null(),
                timestamp: 0,
            };

            // SAFETY: `sender` is valid and owned by this thread; `local_bgra` outlives the call.
            unsafe {
                (library.send_video)(sender, std::ptr::from_ref(&frame));
            }
            last_send = Some(Instant::now());
            burst_remaining = burst_remaining.saturating_sub(1);

            let count = frames_sent.fetch_add(1, Ordering::Relaxed) + 1;
            if count == 1 {
                log::info!(
                    "NDI[{session_id}]: first real NDI frame sent ({}x{}, {} bytes)",
                    info.width,
                    info.height,
                    local_bgra.len()
                );
            } else if count.is_multiple_of(300) {
                log::info!(
                    "NDI[{session_id}]: {count} frames sent (connections={})",
                    connections.load(Ordering::Relaxed)
                );
            }
        }
    }

    // SAFETY: `sender` was created by `NDIlib_send_create` and is destroyed once on thread exit.
    unsafe {
        (library.send_destroy)(sender);
    }
    log::info!("NDI[{session_id}]: sender thread exited cleanly");
}

#[expect(
    clippy::too_many_lines,
    reason = "checks env override, dev repo, app bundle, and OS-specific NDI Runtime paths in order"
)]
fn resolve_library_path() -> Result<PathBuf, NdiError> {
    let mut searched: Vec<PathBuf> = Vec::new();

    // 1. Explicit environment override
    if let Ok(env_path) = std::env::var("NDI_LIBRARY_PATH") {
        let p = PathBuf::from(env_path);
        if p.exists() {
            return Ok(p);
        }
        searched.push(p);
    }

    let rel_candidates: &[&str] = if cfg!(target_os = "macos") {
        &["sdk/ndi/macos/libndi.dylib", "src-tauri/sdk/ndi/macos/libndi.dylib"]
    } else if cfg!(target_os = "windows") {
        &[
            "sdk/ndi/windows/Processing.NDI.Lib.x64.dll",
            "src-tauri/sdk/ndi/windows/Processing.NDI.Lib.x64.dll",
        ]
    } else {
        &[
            "sdk/ndi/linux/libndi.so",
            "sdk/ndi/linux/x86_64/libndi.so.6",
            "sdk/ndi/linux/libndi.so.6",
            "src-tauri/sdk/ndi/linux/libndi.so",
        ]
    };

    // 2. Development repo root (relative to crate manifest dir)
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for rel in rel_candidates {
        let p = repo_root.join(rel);
        if p.exists() {
            return Ok(p);
        }
        searched.push(p);
    }

    // 3. Packaged app bundle / executable-relative paths
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            let bundle_bases = [
                exe_dir.to_path_buf(),
                exe_dir.join("../Resources"),
                exe_dir.join("../Frameworks"),
            ];
            for base in bundle_bases {
                if cfg!(target_os = "macos") {
                    for name in ["libndi.dylib", "sdk/ndi/macos/libndi.dylib"] {
                        let p = base.join(name);
                        if p.exists() {
                            return Ok(p);
                        }
                        searched.push(p);
                    }
                } else if cfg!(target_os = "windows") {
                    for name in [
                        "Processing.NDI.Lib.x64.dll",
                        "sdk/ndi/windows/Processing.NDI.Lib.x64.dll",
                    ] {
                        let p = base.join(name);
                        if p.exists() {
                            return Ok(p);
                        }
                        searched.push(p);
                    }
                } else {
                    for name in ["libndi.so", "libndi.so.6", "sdk/ndi/linux/libndi.so"] {
                        let p = base.join(name);
                        if p.exists() {
                            return Ok(p);
                        }
                        searched.push(p);
                    }
                }
            }
        }
    }

    // 4. Standard system-installed NDI Runtime paths
    let system_candidates: Vec<PathBuf> = if cfg!(target_os = "macos") {
        vec![
            PathBuf::from("/usr/local/lib/libndi.dylib"),
            PathBuf::from("/Library/NDI SDK for Apple/lib/macOS/libndi.dylib"),
            PathBuf::from("/Library/Application Support/NDI/libndi.dylib"),
        ]
    } else if cfg!(target_os = "windows") {
        let mut v = Vec::new();
        for env_key in ["NDI_RUNTIME_DIR_V6", "NDI_RUNTIME_DIR_V5"] {
            if let Ok(dir) = std::env::var(env_key) {
                v.push(PathBuf::from(dir).join("Processing.NDI.Lib.x64.dll"));
            }
        }
        v.push(PathBuf::from(
            r"C:\Program Files\NDI\NDI 6 Runtime\v6\Processing.NDI.Lib.x64.dll",
        ));
        v.push(PathBuf::from(
            r"C:\Program Files\NDI\NDI 5 Runtime\v5\Processing.NDI.Lib.x64.dll",
        ));
        v
    } else {
        vec![
            PathBuf::from("/usr/local/lib/libndi.so"),
            PathBuf::from("/usr/lib/libndi.so"),
            PathBuf::from("/usr/lib/x86_64-linux-gnu/libndi.so"),
        ]
    };

    for p in system_candidates {
        if p.exists() {
            return Ok(p);
        }
        searched.push(p);
    }

    let summary = searched
        .iter()
        .take(5)
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(NdiError::LibraryNotFound(summary))
}

fn load_symbol<'a, T>(
    library: &'a Library,
    symbol: &'static [u8],
    name: &'static str,
) -> Result<Symbol<'a, T>, NdiError> {
    // SAFETY: symbol name is a null-terminated byte string matching the NDI SDK's exported symbols.
    unsafe { library.get::<T>(symbol) }.map_err(|e| NdiError::SymbolLoad {
        symbol: name,
        message: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ndi_library_loads_and_sends_real_frames() {
        let avail = check_availability();
        assert!(
            avail.available,
            "Expected NDI SDK to be available, error: {:?}",
            avail.error
        );
        assert!(avail.sdk_version.is_some());

        let mut runtime = NdiRuntime::default();
        let info = runtime
            .start(
                "test".to_string(),
                NdiStartRequest {
                    source_name: "Logos Unit Test".to_string(),
                    resolution: NdiResolution::R720p,
                    frame_rate: NdiFrameRate::Fps30,
                    alpha_mode: NdiAlphaMode::StraightAlpha,
                },
            )
            .expect("should start real NDI sender");

        assert_eq!(info.width, 1280);
        assert_eq!(info.height, 720);
        assert_eq!(info.fps, 30);
        assert!(info.ndi_full_name.contains("Logos Unit Test"));

        let rgba = vec![128u8; 1280 * 720 * 4];
        runtime
            .send_frame_rgba("test", 1280, 720, &rgba)
            .expect("should accept RGBA frame");

        // Wait briefly for background sender thread to transmit frames to libndi.
        thread::sleep(Duration::from_millis(200));

        let status = runtime
            .current_status("test")
            .expect("session should be active");
        assert!(status.active);
        assert!(status.frames_sent >= 1, "expected at least 1 real NDI frame sent");

        runtime.stop("test");
        assert!(!runtime.is_active("test"));
    }

    #[test]
    fn convert_rgba_to_bgra_handles_all_alpha_modes() {
        let rgba = [200u8, 100, 50, 128];
        let mut out = [0u8; 4];

        convert_rgba_to_bgra(&rgba, &mut out, NdiAlphaMode::NoneOpaque);
        assert_eq!(out, [50, 100, 200, 255]);

        convert_rgba_to_bgra(&rgba, &mut out, NdiAlphaMode::StraightAlpha);
        assert_eq!(out, [50, 100, 200, 128]);

        convert_rgba_to_bgra(&rgba, &mut out, NdiAlphaMode::PremultipliedAlpha);
        assert_eq!(out, [25, 50, 100, 128]);
    }
}
