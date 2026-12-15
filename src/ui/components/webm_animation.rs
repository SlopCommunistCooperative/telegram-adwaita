use std::cell::Cell;
use std::cell::RefCell;
use std::os::raw::c_int;
use std::os::raw::c_uint;
use std::path::Path;
use std::path::PathBuf;
use std::ptr;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gst::prelude::*;
use gtk::gdk;
use gtk::glib;
use matroska_demuxer::DemuxError;
use matroska_demuxer::Frame;
use matroska_demuxer::MatroskaFile;
use matroska_demuxer::TrackType;

/// A single decoded video frame, ready to be turned into a
/// [`gdk::MemoryTexture`].
struct DecodedFrame {
    width: i32,
    height: i32,
    rgba: Vec<u8>,
}

/// The VP8 or VP9 decoder that backs a WebM animation.
///
/// Thin wrapper over `libvpx` that converts the decoded I420 frames
/// into RGBA buffers right away, since the buffers of `libvpx` are
/// reused between frames.
struct Decoder {
    ctx: Box<vpx_sys::vpx_codec_ctx>,
}

// The decoder context is only ever used from the thread that owns it,
// but a worker thread may be the owner, so it must be movable.
unsafe impl Send for Decoder {}

/// The codec of a WebM animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codec {
    Vp8,
    Vp9,
}

impl Codec {
    fn from_codec_id(codec_id: &str) -> Option<Self> {
        match codec_id {
            "V_VP8" => Some(Self::Vp8),
            "V_VP9" => Some(Self::Vp9),
            _ => None,
        }
    }
}

impl Decoder {
    fn new(codec: Codec) -> Result<Self, String> {
        let iface = match codec {
            Codec::Vp8 => unsafe { vpx_sys::vpx_codec_vp8_dx() },
            Codec::Vp9 => unsafe { vpx_sys::vpx_codec_vp9_dx() },
        };

        let mut ctx = Box::new(vpx_sys::vpx_codec_ctx::default());
        let result = unsafe {
            vpx_sys::vpx_codec_dec_init_ver(
                &mut *ctx,
                iface,
                ptr::null(),
                0,
                VPX_DECODER_ABI_VERSION,
            )
        };
        if result != vpx_sys::vpx_codec_err_t::VPX_CODEC_OK {
            return Err(error_message(result));
        }

        Ok(Self { ctx })
    }

    /// Decodes a compressed packet and returns the frames that became
    /// available because of it.
    fn decode(&mut self, data: &[u8]) -> Result<Vec<DecodedFrame>, String> {
        let result = unsafe {
            vpx_sys::vpx_codec_decode(
                &mut *self.ctx,
                data.as_ptr(),
                data.len() as c_uint,
                ptr::null_mut(),
                0,
            )
        };
        if result != vpx_sys::vpx_codec_err_t::VPX_CODEC_OK {
            return Err(error_message(result));
        }

        Ok(self.take_frames())
    }

    /// Signals the end of the stream and returns the frames that were
    /// still buffered.
    fn flush(&mut self) -> Vec<DecodedFrame> {
        let result = unsafe {
            vpx_sys::vpx_codec_decode(&mut *self.ctx, ptr::null(), 0, ptr::null_mut(), 0)
        };

        if result != vpx_sys::vpx_codec_err_t::VPX_CODEC_OK {
            log::warn!("Failed to flush a WebM decoder: {}", error_message(result));
            return Vec::new();
        }

        self.take_frames()
    }

    fn take_frames(&mut self) -> Vec<DecodedFrame> {
        let mut iter = ptr::null();
        let mut frames = Vec::new();

        loop {
            let image = unsafe { vpx_sys::vpx_codec_get_frame(&mut *self.ctx, &mut iter) };
            if image.is_null() {
                break;
            }

            match unsafe { convert_image(&*image) } {
                Ok(Some(frame)) => frames.push(frame),
                Ok(None) => {}
                Err(e) => log::warn!("Skipping an unsupported WebM frame: {e}"),
            }
        }

        frames
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let result = unsafe { vpx_sys::vpx_codec_destroy(&mut *self.ctx) };
        if result != vpx_sys::vpx_codec_err_t::VPX_CODEC_OK {
            log::warn!(
                "Failed to destroy a WebM decoder: {}",
                error_message(result)
            );
        }
    }
}

/// Converts a decoded I420 image to an RGBA buffer.
unsafe fn convert_image(image: &vpx_sys::vpx_image) -> Result<Option<DecodedFrame>, String> {
    if image.fmt != vpx_sys::vpx_img_fmt::VPX_IMG_FMT_I420 {
        // High bit depth stickers are not known to exist in the wild.
        return Ok(None);
    }

    let width = image.d_w as usize;
    let height = image.d_h as usize;
    let strides = image.stride.map(|stride| usize::try_from(stride).ok());
    let [Some(y_stride), Some(u_stride), Some(v_stride), _] = strides else {
        return Err("negative plane stride".to_owned());
    };
    let layout = I420Layout {
        width,
        height,
        y_stride,
        u_stride,
        v_stride,
    };
    let (y_len, chroma_len) = layout.plane_lengths()?;

    // The planes hold `stride` bytes per row but the last row, which may end
    // right after its last pixel.
    let (y_plane, u_plane, v_plane) = unsafe {
        (
            std::slice::from_raw_parts(image.planes[0] as *const u8, y_len),
            std::slice::from_raw_parts(image.planes[1] as *const u8, chroma_len.0),
            std::slice::from_raw_parts(image.planes[2] as *const u8, chroma_len.1),
        )
    };

    let full_range = image.range == vpx_sys::vpx_color_range::VPX_CR_FULL_RANGE;

    Ok(Some(DecodedFrame {
        width: i32::try_from(width).map_err(|e| e.to_string())?,
        height: i32::try_from(height).map_err(|e| e.to_string())?,
        rgba: layout.to_rgba_with_range(y_plane, u_plane, v_plane, full_range),
    }))
}

/// The size and the row strides of an I420 image, whose chroma planes have
/// half the width and the height of the luma plane, rounded up.
struct I420Layout {
    width: usize,
    height: usize,
    y_stride: usize,
    u_stride: usize,
    v_stride: usize,
}

impl I420Layout {
    fn chroma_size(&self) -> (usize, usize) {
        (self.width.div_ceil(2), self.height.div_ceil(2))
    }

    /// The lengths of the luma plane and of the two chroma planes.
    fn plane_lengths(&self) -> Result<(usize, (usize, usize)), String> {
        let (chroma_width, chroma_height) = self.chroma_size();
        if self.y_stride < self.width
            || self.u_stride < chroma_width
            || self.v_stride < chroma_width
        {
            return Err("plane stride shorter than a row".to_owned());
        }

        let plane_len = |stride: usize, row_len: usize, rows: usize| {
            if rows == 0 {
                return Some(0);
            }
            stride.checked_mul(rows - 1)?.checked_add(row_len)
        };
        let overflow = || "image too large".to_owned();

        Ok((
            plane_len(self.y_stride, self.width, self.height).ok_or_else(overflow)?,
            (
                plane_len(self.u_stride, chroma_width, chroma_height).ok_or_else(overflow)?,
                plane_len(self.v_stride, chroma_width, chroma_height).ok_or_else(overflow)?,
            ),
        ))
    }

    /// Converts planes of the lengths of [`Self::plane_lengths`] to RGBA using
    /// standard BT.601 coefficients (studio/TV range by default for VP8/VP9 WebM).
    #[cfg(test)]
    fn to_rgba(&self, y_plane: &[u8], u_plane: &[u8], v_plane: &[u8]) -> Vec<u8> {
        self.to_rgba_with_range(y_plane, u_plane, v_plane, false)
    }

    fn to_rgba_with_range(
        &self,
        y_plane: &[u8],
        u_plane: &[u8],
        v_plane: &[u8],
        full_range: bool,
    ) -> Vec<u8> {
        let width = self.width;
        let (chroma_width, _) = self.chroma_size();
        let mut rgba = vec![0_u8; width * self.height * 4];

        for (row, pixels) in rgba.chunks_exact_mut(width * 4).enumerate() {
            let y_row = &y_plane[row * self.y_stride..][..width];
            let u_row = &u_plane[row / 2 * self.u_stride..][..chroma_width];
            let v_row = &v_plane[row / 2 * self.v_stride..][..chroma_width];

            for (col, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let y = y_row[col] as i32;
                let u = u_row[col / 2] as i32 - 128;
                let v = v_row[col / 2] as i32 - 128;

                let (r, g, b) = if full_range {
                    (
                        y + ((91_881 * v + 32_768) >> 16),
                        y - ((22_554 * u + 46_793 * v + 32_768) >> 16),
                        y + ((116_130 * u + 32_768) >> 16),
                    )
                } else {
                    let c = y - 16;
                    (
                        (76_284 * c + 104_595 * v + 32_768) >> 16,
                        (76_284 * c - 25_625 * u - 53_281 * v + 32_768) >> 16,
                        (76_284 * c + 132_252 * u + 32_768) >> 16,
                    )
                };

                pixel[0] = r.clamp(0, 255) as u8;
                pixel[1] = g.clamp(0, 255) as u8;
                pixel[2] = b.clamp(0, 255) as u8;
                pixel[3] = 255;
            }
        }

        rgba
    }
}

fn error_message(result: vpx_sys::vpx_codec_err_t) -> String {
    unsafe {
        std::ffi::CStr::from_ptr(vpx_sys::vpx_codec_err_to_string(result))
            .to_string_lossy()
            .into_owned()
    }
}

// 3 + VPX_CODEC_ABI_VERSION (4) + VPX_IMAGE_ABI_VERSION (5)
const VPX_DECODER_ABI_VERSION: c_int = 12;

/// A message from a worker thread to its widget.
enum WorkerMessage {
    Frame {
        width: i32,
        height: i32,
        rgba: Vec<u8>,
    },
    Done,
    Failed(String),
}

/// The commands that a widget sends to its worker thread.
enum WorkerCommand {
    Pause,
    Resume,
    Stop,
}

fn run_worker(
    path: PathBuf,
    looped: bool,
    commands: mpsc::Receiver<WorkerCommand>,
    sender: async_channel::Sender<WorkerMessage>,
) {
    let send_failed = |error: String| -> bool {
        // Sending fails when the widget is gone, in which case the
        // worker should exit anyway.
        sender.send_blocking(WorkerMessage::Failed(error)).is_ok()
    };

    loop {
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(e) => {
                send_failed(format!("Failed to open a WebM animation: {e:?}"));
                return;
            }
        };

        let mut mkv = match MatroskaFile::open(file) {
            Ok(mkv) => mkv,
            Err(DemuxError::ElementNotFound(_)) => {
                run_gstreamer_worker(&path, looped, &commands, &sender);
                return;
            }
            Err(e) => {
                send_failed(format!("Failed to demux a WebM animation: {e:?}"));
                return;
            }
        };

        let Some((video_track, codec)) = mkv
            .tracks()
            .iter()
            .find(|t| t.track_type() == TrackType::Video)
            .and_then(|t| {
                Codec::from_codec_id(t.codec_id()).map(|codec| (t.track_number().get(), codec))
            })
        else {
            send_failed("WebM animation has no supported video track".to_owned());
            return;
        };

        let mut decoder = match Decoder::new(codec) {
            Ok(decoder) => decoder,
            Err(e) => {
                send_failed(format!("Failed to create a WebM decoder: {e}"));
                return;
            }
        };

        let mut frame = Frame::default();
        let mut previous_timestamp: Option<u64> = None;
        let mut previous_presented: Option<Instant> = None;

        loop {
            // Handle the commands of the widget, if there are any. The
            // thread is left through the `return`s when the widget is
            // gone and the sender was dropped.
            match commands.try_recv() {
                Ok(WorkerCommand::Pause) => loop {
                    match commands.recv() {
                        Ok(WorkerCommand::Resume) => {
                            // The timing of the animation is relative,
                            // so it just continues where it left off.
                            previous_timestamp = None;
                            previous_presented = None;
                            break;
                        }
                        Ok(WorkerCommand::Stop) | Err(_) => return,
                        Ok(WorkerCommand::Pause) => {}
                    }
                },
                Ok(WorkerCommand::Stop) | Err(mpsc::TryRecvError::Disconnected) => return,
                _ => {}
            }

            match mkv.next_frame(&mut frame) {
                Ok(true) => {}
                Ok(false) => {
                    // The last frames may still be buffered in the
                    // decoder, so it must be flushed. They are presented
                    // right away, since their timing information is
                    // already spent.
                    for decoded in decoder.flush() {
                        if sender
                            .send_blocking(WorkerMessage::Frame {
                                width: decoded.width,
                                height: decoded.height,
                                rgba: decoded.rgba,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    break;
                }
                Err(e) => {
                    send_failed(format!("Failed to demux a WebM frame: {e:?}"));
                    return;
                }
            }

            if frame.track != video_track || frame.is_invisible {
                continue;
            }

            let decoded = match decoder.decode(&frame.data) {
                Ok(decoded) => decoded,
                Err(e) => {
                    send_failed(format!("Failed to decode a WebM frame: {e}"));
                    return;
                }
            };

            if decoded.is_empty() {
                continue;
            }

            // Wait until the frame is due to be presented. Decoding and
            // conversion time is taken into account, so that the
            // animation does not run slower than intended.
            if let (Some(timestamp), Some(presented)) = (previous_timestamp, previous_presented) {
                let due =
                    presented + Duration::from_millis(frame.timestamp.saturating_sub(timestamp));
                let now = Instant::now();
                if due > now {
                    match commands.recv_timeout(due - now) {
                        Ok(WorkerCommand::Stop)
                        | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Ok(WorkerCommand::Pause) => loop {
                            match commands.recv() {
                                Ok(WorkerCommand::Resume) => break,
                                Ok(WorkerCommand::Stop) | Err(_) => return,
                                Ok(WorkerCommand::Pause) => {}
                            }
                        },
                        Ok(WorkerCommand::Resume) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            }
            previous_timestamp = Some(frame.timestamp);
            previous_presented = Some(Instant::now());

            for decoded in decoded {
                if sender
                    .send_blocking(WorkerMessage::Frame {
                        width: decoded.width,
                        height: decoded.height,
                        rgba: decoded.rgba,
                    })
                    .is_err()
                {
                    return;
                }
            }
        }

        if !looped {
            break;
        }
    }

    sender.send_blocking(WorkerMessage::Done).ok();
}

/// Fallback WebM decoder via GStreamer for files missing optional Matroska metadata
/// such as `MuxingApp` / `WritingApp` that `matroska-demuxer` rejects.
fn run_gstreamer_worker(
    path: &Path,
    looped: bool,
    commands: &mpsc::Receiver<WorkerCommand>,
    sender: &async_channel::Sender<WorkerMessage>,
) {
    let send_failed = |error: String| {
        sender.send_blocking(WorkerMessage::Failed(error)).ok();
    };

    if let Err(e) = gst::init() {
        send_failed(format!("Failed to initialize GStreamer for WebM: {e}"));
        return;
    }

    let Some(path_str) = path.to_str() else {
        send_failed("WebM animation path is not valid UTF-8".to_owned());
        return;
    };

    struct GstFrame {
        pts_ms: u64,
        width: i32,
        height: i32,
        rgba: Vec<u8>,
    }

    let stop_pipeline = |pipeline: &gst::Pipeline, frame_rx: mpsc::Receiver<GstFrame>| {
        // Drop receiver first so any blocked fakesink handoff unblocks before state transition.
        drop(frame_rx);
        let _ = pipeline.set_state(gst::State::Null);
    };

    let build_pipeline = || -> Result<(gst::Pipeline, mpsc::Receiver<GstFrame>), String> {
        let pipeline = gst::Pipeline::new();
        let filesrc = gst::ElementFactory::make("filesrc")
            .property("location", path_str)
            .build()
            .map_err(|e| format!("filesrc: {e}"))?;
        let decodebin = gst::ElementFactory::make("decodebin")
            .build()
            .map_err(|e| format!("decodebin: {e}"))?;
        let convert = gst::ElementFactory::make("videoconvert")
            .build()
            .map_err(|e| format!("videoconvert: {e}"))?;
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .build();
        let capsfilter = gst::ElementFactory::make("capsfilter")
            .property("caps", &caps)
            .build()
            .map_err(|e| format!("capsfilter: {e}"))?;
        let fakesink = gst::ElementFactory::make("fakesink")
            .property("signal-handoffs", true)
            .property("sync", false)
            .property("qos", false)
            .build()
            .map_err(|e| format!("fakesink: {e}"))?;

        pipeline
            .add_many([&filesrc, &decodebin, &convert, &capsfilter, &fakesink])
            .map_err(|e| format!("pipeline add_many: {e}"))?;
        gst::Element::link_many([&filesrc, &decodebin])
            .map_err(|e| format!("link filesrc->decodebin: {e}"))?;
        gst::Element::link_many([&convert, &capsfilter, &fakesink])
            .map_err(|e| format!("link convert->fakesink: {e}"))?;

        let convert_weak = convert.downgrade();
        decodebin.connect_pad_added(move |_, src_pad| {
            let Some(convert) = convert_weak.upgrade() else {
                return;
            };
            let is_video = src_pad
                .current_caps()
                .and_then(|c| c.structure(0).map(|s| s.name().starts_with("video/")))
                .unwrap_or(true);
            if !is_video {
                return;
            }
            if let Some(sink_pad) = convert.static_pad("sink") {
                if !sink_pad.is_linked() {
                    let _ = src_pad.link(&sink_pad);
                }
            }
        });

        let (frame_tx, frame_rx) = mpsc::sync_channel::<GstFrame>(2);
        fakesink.connect("handoff", false, move |values| {
            let Ok(buffer) = values[1].get::<gst::Buffer>() else {
                return None;
            };
            let Ok(pad) = values[2].get::<gst::Pad>() else {
                return None;
            };
            let (width, height) = pad.current_caps().and_then(|caps| {
                let s = caps.structure(0)?;
                Some((s.get::<i32>("width").ok()?, s.get::<i32>("height").ok()?))
            })?;
            if width <= 0 || height <= 0 {
                return None;
            }
            let Ok(map) = buffer.map_readable() else {
                return None;
            };
            let w = width as usize;
            let h = height as usize;
            let row_bytes = w * 4;
            let raw = map.as_slice();
            let rgba = if raw.len() == row_bytes * h {
                raw.to_vec()
            } else if raw.len() >= row_bytes * h {
                let stride = raw.len() / h;
                let mut packed = Vec::with_capacity(row_bytes * h);
                for row in 0..h {
                    packed.extend_from_slice(&raw[row * stride..][..row_bytes]);
                }
                packed
            } else {
                return None;
            };
            let pts_ms = buffer.pts().map(|t| t.mseconds()).unwrap_or(0);
            let _ = frame_tx.send(GstFrame {
                pts_ms,
                width,
                height,
                rgba,
            });
            None
        });

        Ok((pipeline, frame_rx))
    };

    loop {
        let (pipeline, frame_rx) = match build_pipeline() {
            Ok(pair) => pair,
            Err(e) => {
                send_failed(format!("Failed to build GStreamer WebM pipeline: {e}"));
                return;
            }
        };

        let Some(bus) = pipeline.bus() else {
            send_failed("Failed to acquire GStreamer bus for WebM".to_owned());
            return;
        };

        if pipeline.set_state(gst::State::Playing).is_err() {
            let _ = pipeline.set_state(gst::State::Null);
            send_failed("Failed to start GStreamer WebM pipeline".to_owned());
            return;
        }

        let mut previous_timestamp: Option<u64> = None;
        let mut previous_presented: Option<Instant> = None;

        'playback: loop {
            match commands.try_recv() {
                Ok(WorkerCommand::Pause) => loop {
                    match commands.recv() {
                        Ok(WorkerCommand::Resume) => {
                            previous_timestamp = None;
                            previous_presented = None;
                            break;
                        }
                        Ok(WorkerCommand::Stop) | Err(_) => {
                            stop_pipeline(&pipeline, frame_rx);
                            return;
                        }
                        Ok(WorkerCommand::Pause) => {}
                    }
                },
                Ok(WorkerCommand::Stop) | Err(mpsc::TryRecvError::Disconnected) => {
                    stop_pipeline(&pipeline, frame_rx);
                    return;
                }
                _ => {}
            }

            match frame_rx.recv_timeout(Duration::from_millis(20)) {
                Ok(frame) => {
                    if let (Some(prev_ts), Some(prev_pres)) =
                        (previous_timestamp, previous_presented)
                    {
                        let due =
                            prev_pres + Duration::from_millis(frame.pts_ms.saturating_sub(prev_ts));
                        let now = Instant::now();
                        if due > now {
                            match commands.recv_timeout(due - now) {
                                Ok(WorkerCommand::Stop)
                                | Err(mpsc::RecvTimeoutError::Disconnected) => {
                                    stop_pipeline(&pipeline, frame_rx);
                                    return;
                                }
                                Ok(WorkerCommand::Pause) => loop {
                                    match commands.recv() {
                                        Ok(WorkerCommand::Resume) => break,
                                        Ok(WorkerCommand::Stop) | Err(_) => {
                                            stop_pipeline(&pipeline, frame_rx);
                                            return;
                                        }
                                        Ok(WorkerCommand::Pause) => {}
                                    }
                                },
                                Ok(WorkerCommand::Resume)
                                | Err(mpsc::RecvTimeoutError::Timeout) => {}
                            }
                        }
                    }
                    previous_timestamp = Some(frame.pts_ms);
                    previous_presented = Some(Instant::now());

                    if sender
                        .send_blocking(WorkerMessage::Frame {
                            width: frame.width,
                            height: frame.height,
                            rgba: frame.rgba,
                        })
                        .is_err()
                    {
                        stop_pipeline(&pipeline, frame_rx);
                        return;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break 'playback,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    while let Some(msg) =
                        bus.pop_filtered(&[gst::MessageType::Eos, gst::MessageType::Error])
                    {
                        match msg.view() {
                            gst::MessageView::Eos(_) => {
                                break 'playback;
                            }
                            gst::MessageView::Error(err) => {
                                let detail = format!(
                                    "Failed to decode WebM via GStreamer: {}",
                                    err.error()
                                );
                                stop_pipeline(&pipeline, frame_rx);
                                send_failed(detail);
                                return;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        stop_pipeline(&pipeline, frame_rx);
        if !looped {
            break;
        }
    }

    sender.send_blocking(WorkerMessage::Done).ok();
}

mod imp {
    use std::sync::OnceLock;

    use super::*;

    #[derive(Debug, Default, glib::Properties)]
    #[properties(wrapper_type = super::WebmAnimation)]
    pub(crate) struct WebmAnimation {
        #[property(get, set, construct_only)]
        path: RefCell<String>,
        #[property(get, construct_only)]
        looped: Cell<bool>,
        #[property(get)]
        pub(super) is_playing: Cell<bool>,
        pub(super) picture: OnceLock<gtk::Picture>,
        pub(super) commands: RefCell<Option<mpsc::Sender<WorkerCommand>>>,
        pub(super) worker: RefCell<Option<std::thread::JoinHandle<()>>>,
        pub(super) generation: Cell<u64>,
        pub(super) failed: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WebmAnimation {
        const NAME: &'static str = "PaplWebmAnimation";
        type Type = super::WebmAnimation;
        type ParentType = adw::Bin;
    }

    #[glib::derived_properties]
    impl ObjectImpl for WebmAnimation {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![glib::subclass::Signal::builder("error").build()])
        }

        fn constructed(&self) {
            self.parent_constructed();

            let picture = gtk::Picture::new();
            self.obj().set_child(Some(&picture));
            self.picture.set(picture).unwrap();
        }

        fn dispose(&self) {
            self.obj().stop_worker();
        }
    }

    impl WidgetImpl for WebmAnimation {
        fn map(&self) {
            self.parent_map();

            let obj = self.obj();

            if self.commands.borrow().is_none() {
                if !self.failed.get() {
                    obj.start();
                }
            } else {
                obj.set_is_playing(true);
                if let Some(commands) = self.commands.borrow().as_ref() {
                    commands.send(WorkerCommand::Resume).ok();
                }
            }
        }

        fn unmap(&self) {
            self.parent_unmap();

            let obj = self.obj();
            obj.set_is_playing(false);
            if let Some(commands) = self.commands.borrow().as_ref() {
                commands.send(WorkerCommand::Pause).ok();
            }
        }
    }

    impl BinImpl for WebmAnimation {}
}

glib::wrapper! {
    pub(crate) struct WebmAnimation(ObjectSubclass<imp::WebmAnimation>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl WebmAnimation {
    pub(crate) fn new(path: &str, looped: bool) -> Self {
        glib::Object::builder()
            .property("path", path)
            .property("looped", looped)
            .build()
    }

    /// Restarts the animation from the beginning.
    pub(crate) fn replay(&self) {
        if self.imp().failed.get() {
            return;
        }

        self.stop_worker();
        self.start();
    }

    fn stop_worker(&self) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get().wrapping_add(1));
        if let Some(commands) = imp.commands.take() {
            let _ = commands.send(WorkerCommand::Stop);
        }
        if let Some(handle) = imp.worker.take() {
            let _ = handle.join();
        }
    }

    /// Connects to the `error` signal, which is emitted when the
    /// animation failed to play.
    pub(crate) fn connect_error<F: Fn(&Self) + 'static>(&self, f: F) {
        self.connect_closure(
            "error",
            false,
            glib::RustClosure::new_local(move |values| {
                let obj = values[0].get::<Self>().unwrap();
                f(&obj);
                None
            }),
        );
    }

    fn start(&self) {
        let imp = self.imp();
        let gen = imp.generation.get().wrapping_add(1);
        imp.generation.set(gen);

        let (commands, command_receiver) = mpsc::channel();
        imp.commands.replace(Some(commands));

        let (sender, receiver) = async_channel::unbounded::<WorkerMessage>();
        let path = PathBuf::from(self.path());
        let looped = self.looped();

        let handle = std::thread::Builder::new()
            .name("webm-animation".to_owned())
            .spawn(move || run_worker(path, looped, command_receiver, sender))
            .expect("failed to spawn a WebM animation thread");
        imp.worker.replace(Some(handle));
        self.set_is_playing(true);

        let obj = self.downgrade();
        glib::spawn_future_local(async move {
            while let Ok(message) = receiver.recv().await {
                let Some(obj) = obj.upgrade() else {
                    break;
                };
                if obj.imp().generation.get() != gen {
                    break;
                }

                match message {
                    WorkerMessage::Frame {
                        width,
                        height,
                        rgba,
                    } => {
                        let texture = gdk::MemoryTexture::new(
                            width,
                            height,
                            gdk::MemoryFormat::R8g8b8a8Premultiplied,
                            &glib::Bytes::from_owned(rgba),
                            width as usize * 4,
                        );
                        obj.imp()
                            .picture
                            .get()
                            .unwrap()
                            .set_paintable(Some(&texture));
                    }
                    WorkerMessage::Done => {
                        // Keep the last frame on screen.
                        obj.set_is_playing(false);
                        break;
                    }
                    WorkerMessage::Failed(error) => {
                        log::warn!("WebM animation failed: {error}");
                        obj.imp().failed.set(true);
                        obj.imp().commands.replace(None);
                        obj.set_is_playing(false);
                        obj.emit_by_name::<()>("error", &[]);
                        break;
                    }
                }
            }
        });
    }

    fn set_is_playing(&self, is_playing: bool) {
        self.imp().is_playing.set(is_playing);
        self.notify("is-playing");
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/ui/components/test-data")
            .join(name)
    }

    /// Runs the worker over a whole file, without looping, and collects the
    /// decoded frames (width, height, RGBA length).
    fn decode_all(path: PathBuf) -> Result<Vec<(i32, i32, usize)>, String> {
        let (_commands_sender, commands) = mpsc::channel();
        let (sender, receiver) = async_channel::unbounded();

        let worker = std::thread::spawn(move || run_worker(path, false, commands, sender));

        let mut frames = vec![];
        let result = loop {
            match receiver.recv_blocking() {
                Ok(WorkerMessage::Frame {
                    width,
                    height,
                    rgba,
                }) => frames.push((width, height, rgba.len())),
                Ok(WorkerMessage::Done) => break Ok(frames),
                Ok(WorkerMessage::Failed(e)) => break Err(e),
                Err(_) => break Err("the worker exited without a result".to_owned()),
            }
        };

        worker.join().unwrap();
        result
    }

    /// The rows of the chroma planes of an odd width are rounded up, and the
    /// last row of a plane may end right after its pixels: the conversion
    /// reads within planes of exactly that size (it read `width / 2 + 1`
    /// chroma bytes per row before).
    #[test]
    fn converts_tightly_packed_planes() {
        for (width, height) in [(4, 4), (5, 3), (1, 1), (6, 2)] {
            let layout = I420Layout {
                width,
                height,
                y_stride: width,
                u_stride: width.div_ceil(2),
                v_stride: width.div_ceil(2),
            };
            let (y_len, (u_len, v_len)) = layout.plane_lengths().unwrap();
            assert_eq!(y_len, width * height);
            assert_eq!(u_len, width.div_ceil(2) * height.div_ceil(2));
            assert_eq!(v_len, u_len);

            let rgba = layout.to_rgba(&vec![255; y_len], &vec![128; u_len], &vec![128; v_len]);
            assert_eq!(rgba.len(), width * height * 4);
            assert!(rgba.iter().all(|&b| b == 255), "{width}x{height}");
        }
    }

    #[test]
    fn converts_yuv_colors_vividly() {
        let layout = I420Layout {
            width: 2,
            height: 2,
            y_stride: 2,
            u_stride: 1,
            v_stride: 1,
        };
        // Studio-range BT.601 pure red (Y=82, U=90, V=240) must produce vivid red, not grayscale.
        let red = layout.to_rgba(&[82; 4], &[90], &[240]);
        assert!(red[0] > 230 && red[1] < 20 && red[2] < 20, "{red:?}");

        // Studio-range BT.601 pure blue (Y=41, U=240, V=110) must produce vivid blue.
        let blue = layout.to_rgba(&[41; 4], &[240], &[110]);
        assert!(blue[0] < 20 && blue[1] < 20 && blue[2] > 230, "{blue:?}");
    }

    #[test]
    fn rejects_short_strides() {
        let layout = I420Layout {
            width: 4,
            height: 2,
            y_stride: 4,
            u_stride: 1,
            v_stride: 2,
        };
        assert!(layout.plane_lengths().is_err());
    }

    #[test]
    fn codec_ids() {
        assert_eq!(Codec::from_codec_id("V_VP8"), Some(Codec::Vp8));
        assert_eq!(Codec::from_codec_id("V_VP9"), Some(Codec::Vp9));
        assert_eq!(Codec::from_codec_id("V_AV1"), None);
    }

    #[test]
    fn decoders_can_be_created() {
        Decoder::new(Codec::Vp8).unwrap();
        Decoder::new(Codec::Vp9).unwrap();
    }

    #[test]
    fn invalid_data_is_an_error() {
        let mut decoder = Decoder::new(Codec::Vp9).unwrap();
        assert!(decoder.decode(&[0xff; 16]).is_err());
    }

    #[test]
    fn decodes_vp9_with_alpha() {
        let frames = decode_all(fixture("vp9-alpha.webm")).unwrap();
        assert_eq!(frames.len(), 6);
        assert!(
            frames.iter().all(|&f| f == (64, 48, 64 * 48 * 4)),
            "{frames:?}"
        );
    }

    #[test]
    fn decodes_vp8() {
        let frames = decode_all(fixture("vp8.webm")).unwrap();
        assert_eq!(frames.len(), 3);
        assert!(
            frames.iter().all(|&f| f == (32, 32, 32 * 32 * 4)),
            "{frames:?}"
        );
    }

    #[test]
    fn missing_file_is_reported() {
        let error = decode_all(fixture("missing.webm")).unwrap_err();
        assert!(error.contains("Failed to open"), "{error}");
    }

    #[test]
    fn non_webm_file_is_reported() {
        let error = decode_all(Path::new(env!("CARGO_MANIFEST_DIR")).join(file!())).unwrap_err();
        assert!(error.contains("Failed to demux"), "{error}");
    }
}
