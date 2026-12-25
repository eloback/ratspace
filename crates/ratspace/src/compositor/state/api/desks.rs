//! Desk methods: list, open, focus, rename, close and plugin metadata.
use super::super::desks::DeskRequest;
use super::State;
use crate::{
    api::{Request, RpcError},
    multiplexer::{desk_external, desk_from_external},
};
use serde_json::{Value, json};

fn archive_param(request: &Request) -> Result<&str, RpcError> {
    request.params["archive"]
        .as_str()
        .ok_or_else(|| RpcError::invalid("archive is required"))
}

impl State {
    pub(super) fn api_desks(&mut self, request: &Request) -> Result<Value, RpcError> {
        match request.method.as_str() {
            "desk.list" => Ok(Value::Array(self.desk_values())),
            "desk.get" => {
                let id = match request.params.get("id") {
                    None | Some(Value::Null) => self.active_desk_id()?,
                    Some(_) => self.desk_param(request)?,
                };
                self.desk_values()
                    .into_iter()
                    .find(|d| d["id"] == desk_external(id))
                    .ok_or_else(|| RpcError::not_found("desk"))
            }
            "desk.open" => {
                let open: DeskRequest = serde_json::from_value(request.params.clone())
                    .map_err(|e| RpcError::new(-32602, format!("invalid desk: {e}")))?;
                let id = self.open_desk(open)?;
                Ok(json!({"id": desk_external(id)}))
            }
            "desk.focus" => {
                let id = self.desk_param(request)?;
                self.switch_desk(id)?;
                Ok(json!({"focused": true}))
            }
            "desk.rename" => {
                let id = self.desk_param(request)?;
                let name = request.params["name"]
                    .as_str()
                    .filter(|n| !n.is_empty() && n.len() <= 64 && !n.contains(char::is_control))
                    .ok_or_else(|| RpcError::invalid("name must be 1 to 64 characters"))?
                    .to_owned();
                let mux = self
                    .multiplexer
                    .as_mut()
                    .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
                if mux
                    .desks()
                    .iter()
                    .any(|d| d.info.name == name && d.info.id != id)
                {
                    return Err(RpcError::invalid("another desk has that name"));
                }
                let desk = mux.desk_mut(id).ok_or_else(|| RpcError::not_found("desk"))?;
                if desk.home {
                    return Err(RpcError::invalid(
                        "the home desk is named by [desks] home_name",
                    ));
                }
                desk.name = name;
                self.redraw_terminal()?;
                self.request_redraw();
                Ok(json!({"renamed": true}))
            }
            "desk.set" => {
                let id = match request.params.get("id") {
                    None | Some(Value::Null) => self.active_desk_id()?,
                    Some(_) => self.desk_param(request)?,
                };
                let text = |key: &str| -> Result<Option<String>, RpcError> {
                    match request.params.get(key) {
                        None | Some(Value::Null) => Ok(None),
                        Some(Value::String(s)) => Ok(Some(s.clone())),
                        Some(_) => Err(RpcError::invalid("cwd and name must be strings")),
                    }
                };
                let (cwd, name) = (text("cwd")?, text("name")?);
                if cwd.is_none() && name.is_none() {
                    return Err(RpcError::invalid("set cwd, name or both"));
                }
                self.set_desk(id, cwd, name)?;
                self.desk_values()
                    .into_iter()
                    .find(|d| d["id"] == desk_external(id))
                    .ok_or_else(|| RpcError::not_found("desk"))
            }
            "desk.close" => {
                let id = self.desk_param(request)?;
                let panes = self.close_desk(id)?;
                Ok(json!({"closing": panes}))
            }
            "desk.meta" => {
                let id = self.desk_param(request)?;
                let mux = self
                    .multiplexer
                    .as_mut()
                    .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
                let desk = mux
                    .desk_mut(id)
                    .ok_or_else(|| RpcError::not_found("desk"))?;
                let mut meta = desk.meta.clone();
                if let Some(set) = request.params.get("set").filter(|v| !v.is_null()) {
                    let set = set
                        .as_object()
                        .ok_or_else(|| RpcError::invalid("set must be an object"))?;
                    for (key, value) in set {
                        if key.is_empty() || key.len() > 128 {
                            return Err(RpcError::invalid("keys are 1 to 128 bytes"));
                        }
                        meta.insert(key.clone(), value.clone());
                    }
                }
                if let Some(unset) = request.params.get("unset").filter(|v| !v.is_null()) {
                    let unset = unset
                        .as_array()
                        .ok_or_else(|| RpcError::invalid("unset must be a list of keys"))?;
                    for key in unset {
                        if let Some(key) = key.as_str() {
                            meta.remove(key);
                        }
                    }
                }
                if serde_json::to_vec(&meta).map_or(0, |v| v.len()) > 64 * 1024 {
                    return Err(RpcError::invalid("desk metadata is limited to 64 KiB"));
                }
                desk.meta = meta;
                Ok(json!(desk.meta))
            }
            "desk.projects" => {
                let mux = self.multiplexer.as_ref();
                let projects: Vec<_> = self
                    .desks
                    .projects()
                    .into_iter()
                    .map(|project| {
                        let desks: Vec<_> = mux
                            .map(|mux| {
                                mux.desks()
                                    .iter()
                                    .filter(|d| d.info.project.as_deref() == Some(&project.name))
                                    .map(|d| desk_external(d.info.id))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut value = json!(project);
                        value["desks"] = json!(desks);
                        value
                    })
                    .collect();
                Ok(Value::Array(projects))
            }
            "desk.archive" => {
                let id = self.desk_param(request)?;
                let (archive, closing) = self
                    .archive_desk(id)
                    .map_err(|e| RpcError::new(-32000, format!("{e:#}")))?;
                Ok(json!({"archive": archive, "closing": closing}))
            }
            "desk.archived" => Ok(Value::Array(self.archived_desks())),
            "desk.unarchive" => {
                let archive = archive_param(request)?;
                let keep = request.params["keep"].as_bool().unwrap_or(false);
                let (id, missing) = self
                    .unarchive_desk(archive, keep)
                    .map_err(|e| RpcError::new(-32000, format!("{e:#}")))?;
                Ok(json!({"id": desk_external(id), "missing": missing}))
            }
            "desk.discard" => {
                let archive = archive_param(request)?;
                self.discard_archive(archive)
                    .map_err(|e| RpcError::new(-32000, format!("{e:#}")))?;
                Ok(json!({"discarded": true}))
            }
            "desk.machines" => Ok(Value::Array(
                self.desks
                    .machines
                    .iter()
                    .map(|m| json!({"name": m.name, "ssh": m.destination(), "ssh_args": m.ssh_args, "gui": m.gui}))
                    .collect(),
            )),
            _ => Err(RpcError::new(-32601, "method not found")),
        }
    }

    fn active_desk_id(&self) -> Result<u64, RpcError> {
        self.multiplexer
            .as_ref()
            .map(|mux| mux.active_desk().id)
            .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))
    }

    /// The desk named by `id`: "desk-N" or a desk name.
    fn desk_param(&self, request: &Request) -> Result<u64, RpcError> {
        let target = request.params["id"]
            .as_str()
            .ok_or_else(|| RpcError::invalid("id is required"))?;
        let mux = self
            .multiplexer
            .as_ref()
            .ok_or_else(|| RpcError::new(-32000, "multiplexer unavailable"))?;
        desk_from_external(target)
            .filter(|id| mux.desk(*id).is_some())
            .or_else(|| {
                mux.desks()
                    .iter()
                    .find(|d| d.info.name == target)
                    .map(|d| d.info.id)
            })
            .ok_or_else(|| RpcError::not_found("desk"))
    }

    /// Desks for the API, each with its most urgent program status.
    pub(super) fn desk_values(&self) -> Vec<Value> {
        let Some(mux) = self.multiplexer.as_ref() else {
            return Vec::new();
        };
        mux.desks()
            .iter()
            .map(|desk| {
                let mut status = None;
                let mut priority = 0;
                for pane in &desk.panes {
                    if let Some(report) = mux.pane(*pane).and_then(|p| p.statuses().indicator())
                        && report.priority() > priority
                    {
                        priority = report.priority();
                        status = Some(report.state);
                    }
                }
                let mut value = json!(desk.info);
                value["active"] = json!(desk.active);
                value["tabs"] = json!(desk.tabs);
                value["panes"] = json!(desk.panes.iter().map(|p| p.external()).collect::<Vec<_>>());
                value["used"] = json!(desk.used);
                value["status"] = json!(status);
                value
            })
            .collect()
    }
}
