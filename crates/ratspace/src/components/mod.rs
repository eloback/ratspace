//! Native components bundled with Ratspace.
pub(crate) mod explorer;

use ratspace_component::workspace::Scope;

#[derive(Clone, Copy)]
pub(crate) struct Launch<'a> {
    pub name: &'a str,
    pub scope: Scope,
}
