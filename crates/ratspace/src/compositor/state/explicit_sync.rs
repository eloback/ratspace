//! Holds client frames back until the GPU has finished drawing them.
//!
//! A client may commit a buffer while its GPU is still rendering into it.
//! Drivers without implicit sync (NVIDIA) let us sample it anyway, which shows
//! as flicker and stale or half-drawn frames. A commit therefore waits for the
//! client's acquire point (linux-drm-syncobj-v1), or else for the fences on
//! the DMA-BUF itself.

use std::os::fd::OwnedFd;

use smithay::{
    backend::drm::{DrmDeviceFd, DrmNode, NodeType},
    delegate_drm_syncobj,
    reexports::{
        calloop::Interest,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::DeviceFd,
    wayland::{
        compositor::{
            BufferAssignment, CompositorHandler, SurfaceAttributes, add_blocker,
            add_pre_commit_hook, with_states,
        },
        dmabuf::get_dmabuf,
        drm_syncobj::{
            DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState, supports_syncobj_eventfd,
        },
    },
};

use super::State;

impl State {
    /// Offers explicit sync on the GPU that renders the output, if its driver
    /// can wait for sync points.
    pub(crate) fn install_explicit_sync(&mut self, node: DrmNode) {
        let Some(path) = node.dev_path_with_type(NodeType::Render) else {
            return;
        };
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) => {
                eprintln!(
                    "ratspace: no explicit sync: open {}: {error}",
                    path.display()
                );
                return;
            }
        };
        let device = DrmDeviceFd::new(DeviceFd::from(OwnedFd::from(file)));
        if supports_syncobj_eventfd(&device) {
            self.syncobj_state = Some(DrmSyncobjState::new::<State>(&self.display_handle, device));
        }
    }

    /// Makes every commit of `surface` wait until its new buffer is drawn.
    pub(super) fn wait_for_buffers(surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, |state, _, surface| {
            let (dmabuf, acquire_point) = with_states(surface, |states| {
                let dmabuf = match &states
                    .cached_state
                    .get::<SurfaceAttributes>()
                    .pending()
                    .buffer
                {
                    Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).ok().cloned(),
                    _ => None,
                };
                let acquire_point = states
                    .cached_state
                    .get::<DrmSyncobjCachedState>()
                    .pending()
                    .acquire_point
                    .clone();
                (dmabuf, acquire_point)
            });
            let (Some(dmabuf), Some(client)) = (dmabuf, surface.client()) else {
                return;
            };
            if let Some(Ok((blocker, source))) = acquire_point.map(|p| p.generate_blocker()) {
                let inserted = state.reload_handle.insert_source(source, {
                    let client = client.clone();
                    move |_, _, state| {
                        let display = state.display_handle.clone();
                        state
                            .client_compositor_state(&client)
                            .blocker_cleared(state, &display);
                        Ok(())
                    }
                });
                if inserted.is_ok() {
                    add_blocker(surface, blocker);
                    return;
                }
            }
            // An error means the buffer is ready already.
            if let Ok((blocker, source)) = dmabuf.generate_blocker(Interest::READ) {
                let inserted = state
                    .reload_handle
                    .insert_source(source, move |_, _, state| {
                        let display = state.display_handle.clone();
                        state
                            .client_compositor_state(&client)
                            .blocker_cleared(state, &display);
                        Ok(())
                    });
                if inserted.is_ok() {
                    add_blocker(surface, blocker);
                }
            }
        });
    }
}

impl DrmSyncobjHandler for State {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.syncobj_state.as_mut()
    }
}

delegate_drm_syncobj!(State);
