mod capture;
#[cfg(feature = "tty")]
mod cursor;
#[cfg(feature = "tty")]
mod tty;
mod winit;

use smithay::backend::renderer::{
    element::{
        memory::MemoryRenderBufferRenderElement, surface::WaylandSurfaceRenderElement,
        utils::RelocateRenderElement,
    },
    gles::GlesRenderer,
};

#[cfg(feature = "tty")]
pub(crate) use tty::TtyOutput;
pub(crate) use winit::WinitOutput;

smithay::backend::renderer::element::render_elements! {
    /// Everything drawn on an output.
    OutputElement<=GlesRenderer>;
    Terminal=MemoryRenderBufferRenderElement<GlesRenderer>,
    Window=RelocateRenderElement<crate::compositor::state::PaneWindowRenderElement<GlesRenderer>>,
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
}
