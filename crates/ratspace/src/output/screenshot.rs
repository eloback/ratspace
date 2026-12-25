//! Screenshots (`ratspace screenshot`): the output is rendered once more
//! into a texture, read back and written as a PAM image (raw RGBA with a
//! text header) for the caller to convert. Ratspace has no screencopy
//! protocol for grim.

use std::{fs, path::Path};

use anyhow::{Context, Result};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen, Texture,
            damage::OutputDamageTracker,
            element::RenderElement,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    output::Output,
    utils::{Physical, Rectangle, Transform},
};

use crate::compositor::state::State;

/// Takes the screenshot `ratspace screenshot` asked for, if any, from the
/// elements of the frame being rendered.
pub(super) fn capture_pending<E: RenderElement<GlesRenderer>>(
    state: &mut State,
    renderer: &mut GlesRenderer,
    output: &Output,
    elements: &[E],
) {
    let Some((path, region)) = state.screenshot.take() else {
        return;
    };
    let scale = output.current_scale().fractional_scale();
    let size = output
        .current_mode()
        .map(|mode| mode.size)
        .unwrap_or_default();
    let full = Rectangle::from_size(size);
    let region = region
        .and_then(|region| region.to_physical_precise_round(scale).intersection(full))
        .unwrap_or(full);
    let clear_color = state.output_clear_color();
    if let Err(error) = capture(renderer, scale, elements, clear_color, region, full, &path) {
        eprintln!("ratspace: screenshot: {error:#}");
    }
}

fn capture<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    scale: f64,
    elements: &[E],
    clear_color: [f32; 4],
    region: Rectangle<i32, Physical>,
    full: Rectangle<i32, Physical>,
    path: &Path,
) -> Result<()> {
    let mut texture: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, (full.size.w, full.size.h).into())
        .context("create screenshot texture")?;
    let mapping = {
        let mut framebuffer = renderer
            .bind(&mut texture)
            .context("bind screenshot texture")?;
        OutputDamageTracker::new(full.size, scale, Transform::Normal)
            .render_output(renderer, &mut framebuffer, 0, elements, clear_color)
            .map_err(|error| anyhow::anyhow!("render screenshot: {error:?}"))?;
        renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::new(
                    (region.loc.x, region.loc.y).into(),
                    (region.size.w, region.size.h).into(),
                ),
                Fourcc::Abgr8888,
            )
            .context("read screenshot")?
    };
    let (width, height) = (mapping.width(), mapping.height());
    let data = renderer.map_texture(&mapping).context("map screenshot")?;
    let mut image = format!(
        "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    )
    .into_bytes();
    image.extend_from_slice(&data[..(width * height * 4) as usize]);
    // Written next to the target and renamed, so a waiting script never
    // reads a partial file.
    let partial = path.with_extension("partial");
    fs::write(&partial, image).with_context(|| format!("write {}", partial.display()))?;
    fs::rename(&partial, path).with_context(|| format!("write {}", path.display()))
}
