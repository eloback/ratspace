//! Picture the whole Space canvas from its panes. Works detached, ignores the
//! camera and includes panes outside the view.
use super::{Capture, Reply, RpcError, State};
use crate::{
    api::server::{CaptureReply, Frame, Picture, SpaceFrame},
    compositor::state::space::Target,
};
use anyhow::Result;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

pub(super) struct SpaceCapture {
    frame: SpaceFrame,
    /// Apps still to render, with the index of their picture.
    apps: Vec<(usize, WlSurface)>,
    current: usize,
    reply: CaptureReply,
}

impl SpaceCapture {
    /// Render one app per pass through the regular window capture.
    fn next(mut self) -> Option<Capture> {
        let Some((index, surface)) = self.apps.pop() else {
            self.reply.send(Ok(Frame::Space(self.frame)));
            return None;
        };
        self.current = index;
        Some(Capture {
            surface,
            reply: Reply::Space(Box::new(self)),
        })
    }

    pub(super) fn rendered(mut self, state: &mut State, result: Result<image::RgbaImage>) {
        // An app may close or have nothing to show yet. Keep its outline.
        self.frame.pictures[self.current].content = result.ok().map(Frame::Window);
        state.api.capture = self.next();
        if state.api.capture.is_some() {
            state.request_redraw();
        }
    }
}

impl State {
    pub(super) fn queue_space_capture(&mut self, reply: CaptureReply) -> Result<(), RpcError> {
        if !self.space.visible || matches!(self.space.transition, Some((_, true))) {
            return Err(RpcError::invalid("switch to Space before capturing it"));
        }
        if self.api.capture.is_some() {
            return Err(RpcError::new(-32000, "another window capture is pending"));
        }
        let (Some(mux), Some(renderer)) = (&self.multiplexer, &self.terminal_renderer) else {
            return Err(RpcError::invalid("display unavailable"));
        };
        let size = self.space.mux_font_size;
        let mut pictures = Vec::new();
        let mut apps = Vec::new();
        for item in &self.space.items {
            let Target::Terminal(id) = item.target else {
                continue;
            };
            let Some(pane) = mux.pane(id).filter(|p| p.is_open()) else {
                continue;
            };
            let mut title = pane.label.as_deref().unwrap_or(pane.title()).to_owned();
            let mut content = None;
            let (side, header, _, _) = self.pane_style.space_content(item.width, item.height);
            if pane.collapsed {
                title = pane.compact().map(str::to_owned).unwrap_or(title);
            } else if let Some(surface) = self.visible_app(id) {
                title = Self::surface_title(surface).unwrap_or(title);
                apps.push((pictures.len(), surface.clone()));
            } else if pane.terminal().is_some() || pane.component_frame().is_some() {
                content = Some(renderer.pane_frame(pane, size));
            }
            pictures.push(Picture {
                id: id.external(),
                title,
                position: (item.x.floor(), item.y.floor()),
                size: (item.width, if pane.collapsed { 1 } else { item.height }),
                inset: (side, header),
                content,
            });
        }
        if pictures.is_empty() {
            return Err(RpcError::invalid("Space is empty"));
        }
        let (font, fg, bg) = renderer.capture_style();
        self.api.capture = SpaceCapture {
            frame: SpaceFrame {
                pictures,
                font,
                size,
                fg,
                bg,
            },
            apps,
            current: 0,
            reply,
        }
        .next();
        if self.api.capture.is_some() {
            self.request_redraw();
        }
        Ok(())
    }
}
