//! Read the launching pane or opt into the whole Ratspace workspace.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

/// Which panes to request. This is a data filter, not a permission boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// The pane that launched this component, even after focus changes.
    #[default]
    Pane,
    /// All panes in this Ratspace instance.
    Workspace,
}

impl Scope {
    /// Initial scope selected by the launcher.
    pub fn current() -> Self {
        match std::env::var("RATSPACE_COMPONENT_SCOPE").as_deref() {
            Ok("workspace") => Self::Workspace,
            _ => Self::Pane,
        }
    }

    /// Notify the compositor when changing the scope of a running component.
    /// Workspace components survive when their original pane closes.
    pub fn activate(self) -> io::Result<()> {
        let id = std::env::var("RATSPACE_PANE")
            .map_err(|_| io::Error::other("missing RATSPACE_PANE"))?;
        call("component.scope", &json!({"id": id, "scope": self}))?;
        Ok(())
    }

    /// Request a snapshot. A closed source yields empty lists, never another pane.
    pub fn snapshot(self) -> io::Result<Value> {
        let params = match self {
            Self::Pane => {
                let id = std::env::var("RATSPACE_SOURCE_PANE")
                    .map_err(|_| io::Error::other("missing RATSPACE_SOURCE_PANE"))?;
                json!({"id": id})
            }
            Self::Workspace => json!({}),
        };
        call("workspace.snapshot", &params)
    }
}

/// Call a workspace method on the instance that launched this component.
pub fn call(method: &str, params: &Value) -> io::Result<Value> {
    let path = std::env::var_os("RATSPACE_SOCKET")
        .ok_or_else(|| io::Error::other("missing RATSPACE_SOCKET"))?;
    Ok(request(UnixStream::connect(path)?, method, params)?.0)
}

#[doc(hidden)]
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
#[doc(hidden)]
pub const MAX_REQUEST: usize = 64 * 1024;

/// Shared with the CLI, which retains the reader for event subscriptions.
#[doc(hidden)]
pub fn request(
    mut stream: UnixStream,
    method: &str,
    params: &Value,
) -> io::Result<(Value, BufReader<UnixStream>)> {
    stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
    let mut request =
        serde_json::to_vec(&json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params}))?;
    request.push(b'\n');
    if request.len() > MAX_REQUEST {
        return Err(io::Error::other("API request exceeds 64 KiB"));
    }
    stream.write_all(&request)?;
    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    if reader.read_line(&mut line)? == 0 {
        return Err(io::Error::other(
            "Ratspace closed the connection without a response",
        ));
    }
    let mut response: Value = serde_json::from_str(&line)?;
    if response["jsonrpc"] != "2.0" || response["id"] != 1 {
        return Err(io::Error::other("unexpected response from Ratspace"));
    }
    if let Some(error) = response.get("error") {
        return Err(io::Error::other(
            error["message"]
                .as_str()
                .unwrap_or("API request failed")
                .to_owned(),
        ));
    }
    let result = response
        .get_mut("result")
        .ok_or_else(|| io::Error::other("missing result from Ratspace"))?
        .take();
    Ok((result, reader))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_defaults_to_the_source_and_rejects_unknown_values() {
        assert_eq!(Scope::default(), Scope::Pane);
        assert_eq!(serde_json::to_value(Scope::Pane).unwrap(), "pane");
        assert_eq!(serde_json::to_value(Scope::Workspace).unwrap(), "workspace");
        assert!(serde_json::from_str::<Scope>(r#""all""#).is_err());
    }
}
