//! Find mistakes in a hand-written workflow that a restore would silently skip.
use super::{Builtin, Workflow};
use serde_json::Value;

type Check = fn(&Value) -> bool;

fn any(_: &Value) -> bool {
    true
}

fn text(value: &Value, limit: usize) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() <= limit && !s.chars().any(|c| c.is_control() && c != '\n'))
}

/// The settings that a built-in component restores, and the one it can't do
/// without. Keep this in step with each component's restore_config.
fn settings(component: &str) -> (&'static [(&'static str, Check)], Option<&'static str>) {
    match component {
        "watcher" => (
            &[
                ("pattern", |v| text(v, 512)),
                ("watching", Value::is_boolean),
            ],
            Some("pattern"),
        ),
        "runner" => (
            &[
                ("command", |v| text(v, 2048)),
                ("interval", |v| {
                    v.as_u64()
                        .is_some_and(|n| crate::components::runner::PERIODS.contains(&n))
                }),
            ],
            Some("command"),
        ),
        "prompt-builder" => (&[("template", Value::is_string)], None),
        "processes" | "ports" => (&[("ports", Value::is_boolean)], None),
        "voice" => (&[("language", Value::is_string)], None),
        "explorer" => (
            &[
                ("recent", Value::is_boolean),
                ("changed_only", Value::is_boolean),
                ("selected", |v| v.is_string() || v.is_null()),
            ],
            None,
        ),
        "diff" => (
            &[("git_only", Value::is_boolean), ("git", Value::is_object)],
            None,
        ),
        _ => (&[], None),
    }
}

const PANE: &[(&str, Check)] = &[
    ("id", any),
    ("cwd", any),
    ("font_scale", any),
    ("pin_all", any),
    ("label", any),
    ("component", any),
    ("resume", any),
];
const COMPONENT: &[(&str, Check)] = &[
    ("name", any),
    ("scope", any),
    ("sources", any),
    ("widget_sources", any),
    ("file", any),
    ("config", any),
];

fn check(value: &Value, known: &[(&str, Check)], place: &str, warnings: &mut Vec<String>) {
    for (key, value) in value.as_object().into_iter().flatten() {
        match known.iter().find(|(name, _)| name == key) {
            None => warnings.push(format!("{place}: unknown key {key:?} is ignored")),
            Some((_, valid)) if !valid(value) => {
                warnings.push(format!("{place}: {key:?} can't be {value} and is ignored"));
            }
            _ => {}
        }
    }
}

impl Workflow {
    /// `source` is the file this workflow was read from.
    pub(crate) fn warnings(&self, source: &Value) -> Vec<String> {
        let mut warnings = Vec::new();
        for (pane, raw) in self
            .panes
            .iter()
            .zip(source["panes"].as_array().into_iter().flatten())
        {
            let place = format!("pane {}", raw["id"]);
            check(raw, PANE, &place, &mut warnings);
            if let Some(cwd) = pane.cwd.as_ref().filter(|cwd| !cwd.is_dir()) {
                let command = if pane.resume.is_some() {
                    " without its command"
                } else {
                    ""
                };
                warnings.push(format!(
                    "{place}: no directory {} here, so it opens in the home directory{command}",
                    cwd.display()
                ));
            } else if pane.cwd.is_none() && pane.resume.is_some() {
                warnings.push(format!(
                    "{place}: \"resume\" needs \"cwd\", so its command is dropped"
                ));
            }
            let Some(component) = &pane.component else {
                continue;
            };
            check(&raw["component"], COMPONENT, &place, &mut warnings);
            // Only an external component knows its own settings.
            if !Builtin::recognizes(&component.name) || component.config.is_null() {
                continue;
            }
            let place = format!("{place}, {} config", component.name);
            if !component.config.is_object() {
                warnings.push(format!("{place}: expected an object, so it is ignored"));
                continue;
            }
            let (known, required) = settings(&component.name);
            check(&component.config, known, &place, &mut warnings);
            if let Some(key) = required.filter(|key| component.config.get(*key).is_none()) {
                warnings.push(format!("{place}: without {key:?} all of it is ignored"));
            }
        }
        warnings
    }
}
