//! Turn the display off and on for clients such as wlopm
//! (wlr-output-power-management-unstable-v1). The viewer owns the display, so
//! this only works while a viewer that can switch it off is attached.
use super::State;
use crate::session::wire::{self, Reply};
use anyhow::Result;
use smithay::reexports::{
    wayland_protocols_wlr::output_power_management::v1::server::{
        zwlr_output_power_manager_v1::{self as manager, ZwlrOutputPowerManagerV1 as Manager},
        zwlr_output_power_v1::{self as power, Mode, ZwlrOutputPowerV1 as Control},
    },
    wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
        backend::ClientId,
    },
};

pub(super) type PowerSwitch = Box<dyn Fn(bool)>;

#[derive(Default)]
pub(super) struct OutputPower {
    off: bool,
    controls: Vec<Control>,
}

impl OutputPower {
    fn mode(&self) -> Mode {
        if self.off { Mode::Off } else { Mode::On }
    }
}

pub(super) fn register(dh: &DisplayHandle) {
    dh.create_global::<State, Manager, _>(1, ());
}

impl State {
    /// Do nothing if the display is already in that state or can't change it.
    pub(super) fn set_output_power(&mut self, on: bool) -> Result<()> {
        if self.output_power.off != on {
            return Ok(());
        }
        let Some(viewer) = self.attachment.as_ref().filter(|a| a.output_power) else {
            return Ok(());
        };
        wire::send(&viewer.socket, &Reply::OutputPower(on), None)?;
        self.output_power.off = !on;
        let mode = self.output_power.mode();
        for control in &self.output_power.controls {
            control.mode(mode);
        }
        Ok(())
    }

    /// The display left with its viewer. The next one starts switched on.
    pub(super) fn drop_output_power(&mut self) {
        self.output_power.off = false;
        for control in self.output_power.controls.drain(..) {
            control.failed();
        }
    }

    /// Apply a change to the display owned by this viewer.
    pub(super) fn switch_display(&mut self, on: bool) {
        if let Some(switch) = &self.power_switch {
            switch(on);
            self.request_redraw();
        }
    }

    #[cfg(feature = "tty")]
    pub(crate) fn set_power_switch(&mut self, switch: impl Fn(bool) + 'static) {
        self.power_switch = Some(Box::new(switch));
    }
}

impl GlobalDispatch<Manager, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<Manager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<Manager, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &Manager,
        request: manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        // Each session has exactly one output.
        if let manager::Request::GetOutputPower { id, .. } = request {
            let control = init.init(id, ());
            if state.attachment.as_ref().is_some_and(|a| a.output_power) {
                control.mode(state.output_power.mode());
                state.output_power.controls.push(control);
            } else {
                control.failed();
            }
        }
    }
}

impl Dispatch<Control, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        control: &Control,
        request: power::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let power::Request::SetMode { mode } = request else {
            return;
        };
        let WEnum::Value(mode) = mode else {
            control.post_error(power::Error::InvalidMode, "invalid power mode");
            return;
        };
        // A control that failed no longer has a display to change.
        if state.output_power.controls.contains(control)
            && let Err(error) = state.set_output_power(mode == Mode::On)
        {
            eprintln!("ratspace: change display power: {error:#}");
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, control: &Control, _: &()) {
        state.output_power.controls.retain(|c| c != control);
    }
}
