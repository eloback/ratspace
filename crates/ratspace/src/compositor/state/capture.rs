//! Screen and window capture for other programs: ext-image-copy-capture-v1,
//! with outputs and windows (ext-foreign-toplevel-list-v1) as its sources.
//! grim takes screenshots through it, and xdg-desktop-portal-wlr shares the
//! screen or a window. `output::capture` draws the frames asked for here.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use smithay::{
    backend::{
        allocator::{Buffer, Format, Fourcc, Modifier, dmabuf::Dmabuf, format::FormatSet},
        drm::DrmNode,
        renderer::{damage::OutputDamageTracker, sync::SyncPoint},
    },
    delegate_foreign_toplevel_list,
    desktop::Window,
    reexports::{
        calloop::{Interest, Mode, PostAction, generic::Generic},
        wayland_protocols::ext::{
            image_capture_source::v1::server::{
                ext_foreign_toplevel_image_capture_source_manager_v1::{
                    self as toplevel_source, ExtForeignToplevelImageCaptureSourceManagerV1,
                },
                ext_image_capture_source_v1::{self, ExtImageCaptureSourceV1},
                ext_output_image_capture_source_manager_v1::{
                    self as output_source, ExtOutputImageCaptureSourceManagerV1,
                },
            },
            image_copy_capture::v1::server::{
                ext_image_copy_capture_cursor_session_v1::{
                    self as cursor_session, ExtImageCopyCaptureCursorSessionV1,
                },
                ext_image_copy_capture_frame_v1::{
                    self as frame, ExtImageCopyCaptureFrameV1, FailureReason,
                },
                ext_image_copy_capture_manager_v1::{
                    self as manager, ExtImageCopyCaptureManagerV1, Options,
                },
                ext_image_copy_capture_session_v1::{
                    self as session, ExtImageCopyCaptureSessionV1,
                },
            },
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_output, wl_shm, wl_surface::WlSurface},
        },
    },
    utils::{Clock, Monotonic, Physical, Rectangle, Size},
    wayland::{
        compositor::with_states,
        dmabuf::get_dmabuf,
        foreign_toplevel_list::{
            ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
        },
        shell::xdg::XdgToplevelSurfaceData,
        shm::with_buffer_contents,
    },
};

use super::State;

/// Shared-memory formats frames can be read back in, opaque first: a client
/// that takes the first one gets no see-through video.
const SHM_FORMATS: [wl_shm::Format; 2] = [wl_shm::Format::Xrgb8888, wl_shm::Format::Argb8888];
const DMABUF_FORMATS: [Fourcc; 4] = [
    Fourcc::Xrgb8888,
    Fourcc::Argb8888,
    Fourcc::Xbgr8888,
    Fourcc::Abgr8888,
];

/// What a capture session shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CaptureSource {
    Output,
    Window(WlSurface),
    /// A window that closed before the capture began.
    Gone,
}

/// Who may see and use the capture globals.
pub(super) struct CaptureGlobal(Box<dyn Fn(&Client) -> bool + Send + Sync>);

pub(crate) struct Capture {
    toplevel_list: ForeignToplevelListState,
    toplevels: Vec<(WlSurface, ForeignToplevelHandle)>,
    /// The GPU that draws the frames, and what it can draw into.
    dmabuf: Option<(DrmNode, Vec<Format>)>,
    pub(crate) sessions: Vec<CaptureSession>,
    next_session: u64,
}

pub(crate) struct CaptureSession {
    id: u64,
    resource: ExtImageCopyCaptureSessionV1,
    pub(crate) source: CaptureSource,
    /// Whether the pointer is drawn into the frames.
    pub(crate) cursor: bool,
    /// The buffer size clients were told to use.
    pub(crate) size: Size<i32, Physical>,
    /// What changed since the last frame of this session.
    pub(crate) damage: Option<OutputDamageTracker>,
    stopped: bool,
    /// The client destroyed the session; its last frame may still be pending.
    destroyed: bool,
    frame: Option<CaptureFrame>,
}

struct CaptureFrame {
    resource: ExtImageCopyCaptureFrameV1,
    buffer: Option<WlBuffer>,
    /// `capture` was sent.
    requested: bool,
    /// The frame was drawn or failed.
    done: bool,
}

/// Where a frame is copied to.
pub(crate) enum CaptureTarget {
    Dmabuf(Dmabuf),
    Shm(WlBuffer, Fourcc),
}

impl CaptureSession {
    /// Whether the client waits for a frame.
    pub(crate) fn wanted(&self) -> bool {
        self.frame
            .as_ref()
            .is_some_and(|frame| frame.requested && !frame.done)
    }

    /// Fails the frame the client waits for.
    pub(crate) fn fail(&mut self, reason: FailureReason) {
        if self.wanted()
            && let Some(frame) = &mut self.frame
        {
            frame.done = true;
            frame.resource.failed(reason);
        }
        // The client never saw what changed.
        self.damage = None;
    }

    fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            self.resource.stopped();
        }
        self.fail(FailureReason::Stopped);
    }
}

pub(super) fn init(display: &DisplayHandle) -> Capture {
    let global = || CaptureGlobal(Box::new(super::launch::local_clients_only(display)));
    display.create_global::<State, ExtOutputImageCaptureSourceManagerV1, _>(1, global());
    display.create_global::<State, ExtForeignToplevelImageCaptureSourceManagerV1, _>(1, global());
    display.create_global::<State, ExtImageCopyCaptureManagerV1, _>(1, global());
    Capture {
        toplevel_list: ForeignToplevelListState::new_with_filter::<State>(
            display,
            super::launch::local_clients_only(display),
        ),
        toplevels: Vec::new(),
        dmabuf: None,
        sessions: Vec::new(),
        next_session: 0,
    }
}

impl State {
    /// Lets clients hand over DMA-BUFs the renderer can draw into.
    pub(crate) fn install_capture_formats(&mut self, node: DrmNode, formats: &FormatSet) {
        let formats = formats
            .iter()
            .filter(|format| DMABUF_FORMATS.contains(&format.code))
            .copied()
            .collect::<Vec<_>>();
        self.capture.dmabuf = (!formats.is_empty()).then_some((node, formats));
    }

    pub(super) fn capture_window_opened(&mut self, surface: &WlSurface) {
        let (title, app_id) = window_names(surface);
        let handle = self
            .capture
            .toplevel_list
            .new_toplevel::<Self>(title, app_id);
        self.capture.toplevels.push((surface.clone(), handle));
    }

    pub(super) fn capture_window_renamed(&mut self, surface: &WlSurface) {
        if let Some((_, handle)) = self.capture.toplevels.iter().find(|(s, _)| s == surface) {
            let (title, app_id) = window_names(surface);
            handle.send_title(&title);
            handle.send_app_id(&app_id);
            handle.send_done();
        }
    }

    pub(super) fn capture_window_closed(&mut self, surface: &WlSurface) {
        if let Some(index) = self
            .capture
            .toplevels
            .iter()
            .position(|(s, _)| s == surface)
        {
            let (_, handle) = self.capture.toplevels.swap_remove(index);
            self.capture.toplevel_list.remove_toplevel(&handle);
        }
        for session in &mut self.capture.sessions {
            if matches!(&session.source, CaptureSource::Window(s) if s == surface) {
                session.stop();
            }
        }
    }

    /// The identifier that names a window to capture tools (`grim -T`).
    pub(super) fn capture_identifier(&self, surface: &WlSurface) -> Option<String> {
        self.capture
            .toplevels
            .iter()
            .find_map(|(s, handle)| (s == surface).then(|| handle.identifier()))
    }

    pub(crate) fn window_for_capture(&self, surface: &WlSurface) -> Option<&Window> {
        self.desktop.elements().find(|window| {
            window
                .toplevel()
                .is_some_and(|toplevel| toplevel.wl_surface() == surface)
        })
    }

    /// The pointer in a window's own logical coordinates, while it is over it.
    pub(crate) fn pointer_in_window(&self, surface: &WlSurface) -> Option<(f64, f64)> {
        let location = self.pointer_location?;
        let (under, _) = self.surface_at_pointer(location)?;
        if self.app_root_surface(&under) != *surface {
            return None;
        }
        let window = self.window_for_capture(surface)?;
        let point = self.window_mapping(window)?.window_point(location.into())
            - window.geometry().loc.to_f64();
        Some((point.x, point.y))
    }

    /// Size of a source in pixels; none while it has no content.
    fn capture_size(&self, source: &CaptureSource) -> Option<Size<i32, Physical>> {
        match source {
            CaptureSource::Output => Some(self.output.as_ref()?.current_mode()?.size),
            CaptureSource::Window(surface) => {
                let scale = self.output.as_ref()?.current_scale().fractional_scale();
                let size: Size<i32, Physical> = self
                    .window_for_capture(surface)?
                    .geometry()
                    .size
                    .to_physical_precise_round(scale);
                (size.w > 0 && size.h > 0).then_some(size)
            }
            CaptureSource::Gone => None,
        }
    }

    /// Tells clients about sources that changed size; they send new buffers.
    pub(crate) fn update_capture_sizes(&mut self) {
        let mut sessions = std::mem::take(&mut self.capture.sessions);
        for session in sessions.iter_mut().filter(|session| !session.stopped) {
            if let Some(size) = self.capture_size(&session.source)
                && size != session.size
            {
                session.size = size;
                self.send_capture_constraints(session);
                session.fail(FailureReason::BufferConstraints);
            }
        }
        self.capture.sessions = sessions;
    }

    fn send_capture_constraints(&self, session: &CaptureSession) {
        let resource = &session.resource;
        resource.buffer_size(session.size.w as u32, session.size.h as u32);
        for format in SHM_FORMATS {
            resource.shm_format(format);
        }
        if let Some((node, formats)) = &self.capture.dmabuf {
            resource.dmabuf_device(node.dev_id().to_ne_bytes().to_vec());
            for code in DMABUF_FORMATS {
                let modifiers: Vec<u8> = formats
                    .iter()
                    .filter(|format| format.code == code)
                    .flat_map(|format| u64::from(format.modifier).to_ne_bytes())
                    .collect();
                if !modifiers.is_empty() {
                    resource.dmabuf_format(code as u32, modifiers);
                }
            }
        }
        resource.done();
    }

    /// The buffer of the frame a session waits for, or why it can't be used.
    pub(crate) fn capture_target(
        &self,
        session: &CaptureSession,
    ) -> Result<CaptureTarget, FailureReason> {
        let buffer = session
            .frame
            .as_ref()
            .and_then(|frame| frame.buffer.as_ref())
            .filter(|buffer| buffer.is_alive())
            .ok_or(FailureReason::Unknown)?;
        let size = (session.size.w, session.size.h);
        if let Ok(dmabuf) = get_dmabuf(buffer) {
            let format = dmabuf.format();
            let known = self.capture.dmabuf.as_ref().is_some_and(|(_, formats)| {
                formats.contains(&format)
                    || (format.modifier == Modifier::Invalid
                        && formats.iter().any(|f| f.code == format.code))
            });
            return if known && (dmabuf.width() as i32, dmabuf.height() as i32) == size {
                Ok(CaptureTarget::Dmabuf(dmabuf.clone()))
            } else {
                Err(FailureReason::BufferConstraints)
            };
        }
        let data = with_buffer_contents(buffer, |_, _, data| data)
            .map_err(|_| FailureReason::BufferConstraints)?;
        let format = match data.format {
            wl_shm::Format::Argb8888 => Fourcc::Argb8888,
            wl_shm::Format::Xrgb8888 => Fourcc::Xrgb8888,
            _ => return Err(FailureReason::BufferConstraints),
        };
        if (data.width, data.height) != size {
            return Err(FailureReason::BufferConstraints);
        }
        Ok(CaptureTarget::Shm(buffer.clone(), format))
    }

    /// Hands a drawn frame to its client once the GPU is done with it.
    pub(crate) fn finish_capture(
        &self,
        session: &mut CaptureSession,
        damage: &[Rectangle<i32, Physical>],
        sync: &SyncPoint,
    ) {
        let Some(frame) = &mut session.frame else {
            return;
        };
        frame.done = true;
        let resource = frame.resource.clone();
        resource.transform(wl_output::Transform::Normal);
        for rect in damage {
            resource.damage(rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
        }
        let now = Duration::from(Clock::<Monotonic>::new().now());
        resource.presentation_time(
            (now.as_secs() >> 32) as u32,
            now.as_secs() as u32,
            now.subsec_nanos(),
        );
        if !sync.is_reached()
            && let Some(fence) = sync.export()
        {
            let resource = resource.clone();
            let waiting = self.reload_handle.insert_source(
                Generic::new(fence, Interest::READ, Mode::OneShot),
                move |_, _, state| {
                    resource.ready();
                    let _ = state.display_handle.flush_clients();
                    Ok(PostAction::Remove)
                },
            );
            if waiting.is_ok() {
                return;
            }
        }
        let _ = sync.wait();
        resource.ready();
    }

    fn start_capture(
        &mut self,
        id: u64,
        resource: ExtImageCopyCaptureSessionV1,
        source: CaptureSource,
        cursor: bool,
    ) {
        let gone = match &source {
            CaptureSource::Output => self.output.is_none(),
            CaptureSource::Window(surface) => self.window_for_capture(surface).is_none(),
            CaptureSource::Gone => true,
        };
        let mut session = CaptureSession {
            id,
            resource,
            // A window without content yet gets its size when it has some.
            size: self.capture_size(&source).unwrap_or((1, 1).into()),
            source,
            cursor,
            damage: None,
            stopped: false,
            destroyed: false,
            frame: None,
        };
        if gone {
            session.stop();
        } else {
            self.send_capture_constraints(&session);
        }
        self.capture.sessions.push(session);
    }

    fn next_capture_id(&mut self) -> u64 {
        self.capture.next_session += 1;
        self.capture.next_session
    }

    fn capture_session(&mut self, id: u64) -> Option<&mut CaptureSession> {
        self.capture.sessions.iter_mut().find(|s| s.id == id)
    }
}

fn window_names(surface: &WlSurface) -> (String, String) {
    with_states(surface, |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|data| data.lock().ok())
            .map(|data| {
                (
                    data.title.clone().unwrap_or_default(),
                    data.app_id.clone().unwrap_or_default(),
                )
            })
            .unwrap_or_default()
    })
}

impl ForeignToplevelListHandler for State {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.capture.toplevel_list
    }
}
delegate_foreign_toplevel_list!(State);

macro_rules! capture_global {
    ($interface:ty) => {
        impl GlobalDispatch<$interface, CaptureGlobal> for State {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$interface>,
                _: &CaptureGlobal,
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }

            fn can_view(client: Client, global: &CaptureGlobal) -> bool {
                (global.0)(&client)
            }
        }
    };
}
capture_global!(ExtOutputImageCaptureSourceManagerV1);
capture_global!(ExtForeignToplevelImageCaptureSourceManagerV1);
capture_global!(ExtImageCopyCaptureManagerV1);

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtOutputImageCaptureSourceManagerV1,
        request: output_source::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        // There is one output, so it doesn't matter which one was named.
        if let output_source::Request::CreateSource { source, .. } = request {
            data_init.init(source, CaptureSource::Output);
        }
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: toplevel_source::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let toplevel_source::Request::CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            let window = ForeignToplevelHandle::from_resource(&toplevel_handle)
                .map(|handle| handle.identifier())
                .and_then(|identifier| {
                    state
                        .capture
                        .toplevels
                        .iter()
                        .find_map(|(s, h)| (h.identifier() == identifier).then(|| s.clone()))
                });
            data_init.init(
                source,
                window.map_or(CaptureSource::Gone, CaptureSource::Window),
            );
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, CaptureSource> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtImageCaptureSourceV1,
        _: ext_image_capture_source_v1::Request,
        _: &CaptureSource,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        // Only destroy; sessions keep a copy of the source.
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ExtImageCopyCaptureManagerV1,
        request: manager::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::CreateSession {
                session,
                source,
                options,
            } => {
                let id = state.next_capture_id();
                let session = data_init.init(session, id);
                let WEnum::Value(options) = options else {
                    resource.post_error(manager::Error::InvalidOption, "unknown options");
                    return;
                };
                let source = source
                    .data::<CaptureSource>()
                    .cloned()
                    .unwrap_or(CaptureSource::Gone);
                state.start_capture(id, session, source, options.contains(Options::PaintCursors));
            }
            // Capturing the pointer image by itself is not supported: its
            // session is stopped as soon as it is made.
            manager::Request::CreatePointerCursorSession { session, .. } => {
                data_init.init(session, AtomicBool::new(false));
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, AtomicBool> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ExtImageCopyCaptureCursorSessionV1,
        request: cursor_session::Request,
        created: &AtomicBool,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let cursor_session::Request::GetCaptureSession { session } = request {
            let id = state.next_capture_id();
            let session = data_init.init(session, id);
            if created.swap(true, Ordering::Relaxed) {
                resource.post_error(
                    cursor_session::Error::DuplicateSession,
                    "the capture session was already created",
                );
                return;
            }
            state.start_capture(id, session, CaptureSource::Gone, false);
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, u64> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ExtImageCopyCaptureSessionV1,
        request: session::Request,
        id: &u64,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let session::Request::CreateFrame { frame } = request {
            let frame = data_init.init(frame, *id);
            let Some(session) = state.capture_session(*id) else {
                return;
            };
            if session.frame.is_some() {
                resource.post_error(
                    session::Error::DuplicateFrame,
                    "the previous frame still exists",
                );
                return;
            }
            session.frame = Some(CaptureFrame {
                resource: frame,
                buffer: None,
                requested: false,
                done: false,
            });
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &ExtImageCopyCaptureSessionV1, id: &u64) {
        if let Some(session) = state.capture_session(*id) {
            session.destroyed = true;
        }
        state
            .capture
            .sessions
            .retain(|s| !s.destroyed || s.frame.is_some());
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, u64> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ExtImageCopyCaptureFrameV1,
        request: frame::Request,
        id: &u64,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if matches!(request, frame::Request::Destroy) {
            return;
        }
        let Some(session) = state.capture_session(*id) else {
            return;
        };
        let stopped = session.stopped;
        let Some(frame) = session
            .frame
            .as_mut()
            .filter(|frame| frame.resource == *resource)
        else {
            return;
        };
        if frame.requested {
            resource.post_error(
                frame::Error::AlreadyCaptured,
                "capture was already requested",
            );
            return;
        }
        match request {
            frame::Request::AttachBuffer { buffer } => frame.buffer = Some(buffer),
            // Frames are always drawn whole, so only the arguments matter.
            frame::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } if x < 0 || y < 0 || width <= 0 || height <= 0 => {
                resource.post_error(frame::Error::InvalidBufferDamage, "invalid buffer damage");
            }
            frame::Request::Capture => {
                if frame.buffer.is_none() {
                    resource.post_error(frame::Error::NoBuffer, "no buffer attached");
                    return;
                }
                frame.requested = true;
                if stopped {
                    session.fail(FailureReason::Stopped);
                } else {
                    state.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ExtImageCopyCaptureFrameV1, id: &u64) {
        if let Some(session) = state.capture_session(*id)
            && session
                .frame
                .as_ref()
                .is_some_and(|frame| frame.resource == *resource)
        {
            session.frame = None;
        }
        state
            .capture
            .sessions
            .retain(|s| !s.destroyed || s.frame.is_some());
    }
}
