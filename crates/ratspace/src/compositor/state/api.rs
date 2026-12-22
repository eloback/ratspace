//! Workspace API implementation; all state access runs on the compositor loop.
use super::{State, space::Target};
use crate::{
    api::{
        Request, Response, RpcError,
        server::{Server, Subscriber},
    },
    multiplexer::{LayoutMode, PaneId},
};
use anyhow::{Context, Result};
use rustc_hash::FxHashMap;
use serde_json::{Value, json};
use smithay::reexports::calloop::{EventLoop, channel};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use std::time::Instant;

mod events;
mod snapshot;

#[derive(Default)]
pub(super) struct WorkspaceApi {
    server: Option<Server>,
    app_ids: FxHashMap<WlSurface, u64>,
    next_app_id: u64,
    subscribers: Vec<Subscriber>,
    snapshot: Option<Value>,
    sequence: u64,
    last_check: Option<Instant>,
}

impl WorkspaceApi {
    pub(super) fn register_app(&mut self, surface: WlSurface) {
        self.next_app_id += 1;
        self.app_ids.insert(surface, self.next_app_id);
    }

    pub(super) fn unregister_app(&mut self, surface: &WlSurface) {
        self.app_ids.remove(surface);
    }
}

impl State {
    pub(in crate::compositor) fn start_api(
        &mut self,
        event_loop: &mut EventLoop<'static, State>,
    ) -> Result<()> {
        let (sender, receiver) = channel::channel();
        let server = Server::start(event_loop, sender)?;
        self.environment.insert(
            "RATSPACE_SOCKET".into(),
            server
                .path()
                .to_str()
                .context("API socket path is not UTF-8")?
                .to_owned(),
        );
        event_loop
            .handle()
            .insert_source(receiver, |event, _, state| {
                if let channel::Event::Msg(message) = event {
                    let response = if let Some(subscription) = message.subscription {
                        state.api_subscribe(message.request, subscription)
                    } else {
                        let request = message.request;
                        match state.api_request(&request) {
                            Ok(value) => Response::success(request.id, value),
                            Err(error) => Response::error(request.id, error.code, error.message),
                        }
                    };
                    let _ = message.reply.send(response);
                }
            })
            .map_err(|error| anyhow::anyhow!("register API listener: {error:?}"))?;
        self.api.server = Some(server);
        Ok(())
    }

    pub(in crate::compositor) fn shell_environment(
        &self,
    ) -> &std::collections::HashMap<String, String> {
        &self.environment
    }

    fn api_request(&mut self, request: &Request) -> Result<Value, RpcError> {
        if matches!(
            request.method.as_str(),
            "tab.focus" | "pane.focus" | "app.focus"
        ) && (self.layer_focus.is_some()
            || self.resize_mode
            || matches!(self.space.transition, Some((_, true))))
        {
            return Err(RpcError::new(
                -32000,
                "workspace focus is temporarily unavailable",
            ));
        }
        match request.method.as_str() {
            "ping" => Ok(json!({"version": 1})),
            "api.list" => Ok(json!([
                {"method":"ping", "description":"Check the API version"},
                {"method":"api.list", "description":"List API methods"},
                {"method":"workspace.snapshot", "description":"Read the workspace"},
                {"method":"tab.list", "description":"List tabs"},
                {"method":"tab.get", "description":"Inspect a tab"},
                {"method":"tab.focus", "description":"Focus a tab"},
                {"method":"pane.list", "description":"List terminal panes"},
                {"method":"pane.get", "description":"Inspect a terminal pane"},
                {"method":"pane.focus", "description":"Focus a terminal pane"},
                {"method":"app.list", "description":"List graphical apps"},
                {"method":"app.get", "description":"Inspect a graphical app"},
                {"method":"app.focus", "description":"Focus a graphical app"},
                {"method":"events.subscribe", "description":"Subscribe to workspace snapshots"}
            ])),
            "workspace.snapshot" => Ok(self.api_snapshot()?),
            "tab.list" | "pane.list" | "app.list" | "tab.get" | "pane.get" | "app.get" => {
                let (kind, key) = match request.method.as_str() {
                    "tab.list" | "tab.get" => ("tab", "tabs"),
                    "pane.list" | "pane.get" => ("pane", "panes"),
                    _ => ("app", "apps"),
                };
                let mut snapshot = self.api_snapshot()?;
                if request.method.ends_with(".list") {
                    return Ok(snapshot[key].take());
                }
                let id = request.selector()?;
                let current = if kind == "pane" { "active" } else { "focused" };
                snapshot[key]
                    .as_array_mut()
                    .and_then(|items| {
                        items.iter_mut().find(|item| match id {
                            Some(id) => item["id"] == id,
                            None => item[current] == true,
                        })
                    })
                    .map(Value::take)
                    .ok_or_else(|| RpcError::not_found(kind))
            }
            "tab.focus" => {
                let target = request.required_id()?;
                let mux = self
                    .multiplexer
                    .as_ref()
                    .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
                let index = mux
                    .tab_info()
                    .find_map(|tab| (tab.id == target || tab.number == target).then_some(tab.index))
                    .ok_or_else(|| RpcError::not_found("tab"))?;
                self.select_tab(index)?;
                if self.space.visible {
                    self.sync_space_focus();
                    self.pan_space_tab();
                    self.display_handle
                        .flush_clients()
                        .context("flush Wayland clients")?;
                    self.redraw_terminal()?;
                }
                self.request_redraw();
                Ok(json!({"focused": true}))
            }
            "pane.focus" => {
                let target = request.required_id()?;
                let pane = PaneId::from_external(target)
                    .ok_or_else(|| RpcError::invalid("invalid pane id"))?;
                self.api_focus_target(pane, None)?;
                Ok(json!({"focused": true}))
            }
            "app.focus" => {
                let target = request.required_id()?;
                let app_id = target
                    .strip_prefix("app-")
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| RpcError::invalid("invalid app id"))?;
                let surface = self
                    .api
                    .app_ids
                    .iter()
                    .find_map(|(surface, id)| (*id == app_id).then(|| surface.clone()))
                    .ok_or_else(|| RpcError::not_found("app"))?;
                let pane = self
                    .window_pane_id(&surface)
                    .ok_or_else(|| RpcError::new(-32004, "app has no pane"))?;
                self.api_focus_target(pane, Some(surface))?;
                Ok(json!({"focused": true}))
            }
            _ => Err(RpcError::new(-32601, "method not found")),
        }
    }

    fn api_focus_target(
        &mut self,
        pane: PaneId,
        surface: Option<WlSurface>,
    ) -> Result<(), RpcError> {
        let tab = self
            .multiplexer
            .as_ref()
            .and_then(|m| m.tab_for_pane(pane))
            .ok_or_else(|| RpcError::not_found("pane"))?;
        self.select_tab(tab)?;
        let mux = self
            .multiplexer
            .as_mut()
            .context("multiplexer unavailable")?;
        let relayout = mux.focus_pane(pane)
            && (mux.layout_mode() == LayoutMode::Scrolling
                || mux.floating_pane_ids().next().is_some());
        if self
            .window_fade
            .as_ref()
            .is_some_and(|fade| fade.pane == pane)
        {
            self.window_fade = None;
        }
        if let Some(surface) = &surface {
            self.terminal_visible_panes.remove(&pane);
            let window = self
                .desktop
                .elements()
                .find(|window| {
                    window
                        .toplevel()
                        .is_some_and(|toplevel| toplevel.wl_surface() == surface)
                })
                .cloned();
            if let Some(window) = window {
                self.desktop.raise_element(&window, true);
                // Pane navigation returns to the most recently raised window.
                if let Some(index) = self.window_panes.iter().position(|(s, _)| s == surface) {
                    let owner = self.window_panes.remove(index);
                    self.window_panes.push(owner);
                }
            }
        } else if self.window_panes.iter().any(|(_, id)| *id == pane) {
            self.terminal_visible_panes.insert(pane);
        }
        if self.space.visible {
            let target = surface.map(Target::App).unwrap_or(Target::Terminal(pane));
            self.raise_space_pane(&target);
            if let Some(index) = self
                .space
                .items
                .iter()
                .position(|item| item.target == target)
            {
                let item = self.space.items.remove(index);
                self.space.items.push(item);
            }
            self.space.selected = Some(target.clone());
            self.space_focus(Some(target));
            self.follow_space_pane();
        } else {
            self.set_app_focus(surface);
            if relayout {
                self.resize_terminal()?;
                self.request_redraw();
                return Ok(());
            }
        }
        self.redraw_terminal()?;
        self.display_handle
            .flush_clients()
            .context("flush Wayland clients")?;
        self.request_redraw();
        Ok(())
    }
}
