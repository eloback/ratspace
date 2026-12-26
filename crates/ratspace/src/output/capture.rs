//! Draws the frames other programs capture (`compositor::state::capture`):
//! the output as it is shown, or one window by itself, also when it is hidden.

use anyhow::{Context, Result, anyhow, ensure};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::{AsRenderElements, surface::WaylandSurfaceRenderElement},
            gles::{GlesRenderer, GlesTarget, GlesTexture},
            sync::SyncPoint,
        },
    },
    output::Output,
    reexports::{
        wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_frame_v1::FailureReason,
        wayland_server::protocol::wl_buffer::WlBuffer,
    },
    utils::{Physical, Point, Rectangle, Size, Transform},
    wayland::shm::with_buffer_contents_mut,
};

use super::OutputElement;
use crate::compositor::state::{CaptureSource, CaptureTarget, State};

/// Copies the frame being rendered to every client that waits for one. The
/// first `cursor` elements are the pointer; `draw_cursor` draws it again at
/// another logical position.
pub(super) fn render_captures(
    state: &mut State,
    renderer: &mut GlesRenderer,
    output: &Output,
    elements: &[OutputElement],
    cursor: usize,
    mut draw_cursor: impl FnMut(&mut GlesRenderer, &State, (f64, f64)) -> Result<Vec<OutputElement>>,
) {
    if state.capture.sessions.is_empty() {
        return;
    }
    state.update_capture_sizes();
    let scale = output.current_scale().fractional_scale();
    let mut sessions = std::mem::take(&mut state.capture.sessions);
    for session in sessions.iter_mut().filter(|session| session.wanted()) {
        let window_elements;
        let (elements, clear_color) = match &session.source {
            CaptureSource::Output if session.cursor => (elements, state.output_clear_color()),
            CaptureSource::Output => (&elements[cursor..], state.output_clear_color()),
            CaptureSource::Window(surface) => {
                let Some(window) = state
                    .window_for_capture(surface)
                    .filter(|window| !window.geometry().is_empty())
                else {
                    continue;
                };
                let mut drawn = Vec::new();
                if session.cursor
                    && let Some(position) = state.pointer_in_window(surface)
                {
                    match draw_cursor(renderer, state, position) {
                        Ok(cursor) => drawn.extend(cursor),
                        Err(error) => eprintln!("ratspace: capture the pointer: {error:#}"),
                    }
                }
                // Client shadows stay outside the frame.
                let origin: Point<i32, Physical> =
                    window.geometry().loc.to_physical_precise_round(scale);
                drawn.extend(
                    AsRenderElements::<GlesRenderer>::render_elements::<
                        WaylandSurfaceRenderElement<GlesRenderer>,
                    >(
                        window,
                        renderer,
                        Point::from((-origin.x, -origin.y)),
                        scale.into(),
                        1.0,
                    )
                    .into_iter()
                    .map(OutputElement::Surface),
                );
                window_elements = drawn;
                (&window_elements[..], [0.0; 4])
            }
            CaptureSource::Gone => continue,
        };
        let target = match state.capture_target(session) {
            Ok(target) => target,
            Err(reason) => {
                session.fail(reason);
                continue;
            }
        };
        // Nothing new since the last frame: the client waits for a change.
        let size = session.size;
        let damage = match session
            .damage
            .get_or_insert_with(|| OutputDamageTracker::new(size, scale, Transform::Normal))
            .damage_output(1, elements)
        {
            Ok((Some(damage), _)) if !damage.is_empty() => damage.clone(),
            _ => continue,
        };
        let copied = match target {
            CaptureTarget::Dmabuf(mut dmabuf) => renderer
                .bind(&mut dmabuf)
                .context("bind capture buffer")
                .and_then(|mut framebuffer| {
                    draw(
                        renderer,
                        &mut framebuffer,
                        size,
                        scale,
                        elements,
                        clear_color,
                    )
                }),
            CaptureTarget::Shm(buffer, format) => copy_to_shm(
                renderer,
                &buffer,
                format,
                size,
                scale,
                elements,
                clear_color,
            ),
        };
        match copied {
            Ok(sync) => state.finish_capture(session, &damage, &sync),
            Err(error) => {
                eprintln!("ratspace: capture: {error:#}");
                session.fail(FailureReason::Unknown);
            }
        }
    }
    state.capture.sessions = sessions;
    let _ = state.display_handle().clone().flush_clients();
}

fn draw(
    renderer: &mut GlesRenderer,
    framebuffer: &mut GlesTarget<'_>,
    size: Size<i32, Physical>,
    scale: f64,
    elements: &[OutputElement],
    clear_color: [f32; 4],
) -> Result<SyncPoint> {
    OutputDamageTracker::new(size, scale, Transform::Normal)
        .render_output(renderer, framebuffer, 0, elements, clear_color)
        .map(|rendered| rendered.sync)
        .map_err(|error| anyhow!("render capture: {error:?}"))
}

fn copy_to_shm(
    renderer: &mut GlesRenderer,
    buffer: &WlBuffer,
    format: Fourcc,
    size: Size<i32, Physical>,
    scale: f64,
    elements: &[OutputElement],
    clear_color: [f32; 4],
) -> Result<SyncPoint> {
    let mut texture: GlesTexture = renderer
        .create_buffer(format, (size.w, size.h).into())
        .context("create capture texture")?;
    let mapping = {
        let mut framebuffer = renderer
            .bind(&mut texture)
            .context("bind capture texture")?;
        // Mapping the copy waits for the GPU.
        let _ = draw(
            renderer,
            &mut framebuffer,
            size,
            scale,
            elements,
            clear_color,
        )?;
        renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::from_size((size.w, size.h).into()),
                format,
            )
            .context("read capture")?
    };
    let pixels = renderer.map_texture(&mapping).context("map capture")?;
    let row = size.w as usize * 4;
    ensure!(pixels.len() >= row * size.h as usize, "short capture");
    with_buffer_contents_mut(buffer, |target, len, data| {
        let (offset, stride) = (usize::try_from(data.offset)?, usize::try_from(data.stride)?);
        ensure!(
            stride >= row && offset + stride * (size.h as usize - 1) + row <= len,
            "capture buffer is too small"
        );
        for (line, source) in pixels.chunks_exact(row).take(size.h as usize).enumerate() {
            // The client may change this memory at any time, so it is only
            // written through the pointer. The bounds were checked above.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    source.as_ptr(),
                    target.add(offset + line * stride),
                    row,
                );
            }
        }
        Ok(())
    })
    .context("write capture buffer")??;
    Ok(SyncPoint::signaled())
}
