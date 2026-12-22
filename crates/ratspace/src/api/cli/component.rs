use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub(crate) enum ComponentCommand {
    /// Create a standalone Rust component. Preview it with cargo run.
    New {
        /// New project directory, e.g. my-panel.
        path: PathBuf,
        /// Local ratspace-component crate, if the original checkout has moved.
        #[arg(long, value_name = "PATH")]
        sdk: Option<PathBuf>,
    },
}

impl ComponentCommand {
    pub(super) fn run(self, json: bool) -> Result<()> {
        let Self::New { path, sdk } = self;
        let sdk = sdk
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../ratspace-component"));
        create(&path, &sdk)?;
        if json {
            println!("{}", serde_json::json!({"path": path.to_string_lossy()}));
        } else {
            println!(
                "Created {}. Edit src/main.rs to build your component.",
                path.display()
            );
            println!("Preview with cargo run in the new directory. Press Ctrl+C to exit.");
        }
        Ok(())
    }
}

fn create(path: &Path, sdk: &Path) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("expected a project directory name")?;
    ensure!(
        name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
        "start the project name with a letter and use only letters, numbers, - or _"
    );
    let sdk = sdk.canonicalize().with_context(|| {
        format!(
            "cannot locate the SDK at {}. Use --sdk /path/to/ratspace/crates/ratspace-component",
            sdk.display()
        )
    })?;
    let manifest = fs::read_to_string(sdk.join("Cargo.toml"))
        .with_context(|| format!("read SDK manifest in {}", sdk.display()))?;
    let package: toml::Value = toml::from_str(&manifest).context("parse SDK manifest")?;
    ensure!(
        package
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
            == Some("ratspace-component")
            && sdk.join("src/lib.rs").is_file(),
        "expected the ratspace-component crate at {}",
        sdk.display()
    );
    let sdk = toml::Value::String(sdk.to_str().context("SDK path is not UTF-8")?.into());
    // An empty workspace keeps the component independent even inside another checkout.
    let manifest = format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

[dependencies]
ratspace-component = {{ path = {sdk} }}

[workspace]
"#
    );
    fs::create_dir(path).with_context(|| format!("create new directory {}", path.display()))?;
    fs::create_dir(path.join("src"))?;
    fs::write(path.join("Cargo.toml"), manifest)?;
    fs::write(path.join("src/main.rs"), ratspace_component::STARTER)?;
    fs::write(path.join(".gitignore"), "/target\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_standalone_project_without_overwriting_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("my-panel");
        let sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ratspace-component");
        create(&path, &sdk).unwrap();
        let manifest: toml::Value =
            toml::from_str(&fs::read_to_string(path.join("Cargo.toml")).unwrap()).unwrap();
        assert_eq!(manifest["package"]["name"].as_str(), Some("my-panel"));
        assert_eq!(
            manifest["dependencies"]["ratspace-component"]["path"].as_str(),
            sdk.canonicalize().unwrap().to_str()
        );
        assert!(manifest["workspace"].is_table());
        let main = path.join("src/main.rs");
        assert_eq!(
            fs::read_to_string(&main).unwrap(),
            ratspace_component::STARTER
        );
        fs::write(&main, "custom code").unwrap();
        assert!(create(&path, &sdk).is_err());
        assert_eq!(fs::read_to_string(main).unwrap(), "custom code");
    }

    #[test]
    fn bad_name_or_missing_sdk_leaves_no_project() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("my-panel");
        assert!(
            create(
                &dir.path().join("bad name"),
                Path::new(env!("CARGO_MANIFEST_DIR"))
            )
            .is_err()
        );
        assert!(create(&path, dir.path()).is_err());
        let other_crate = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ratatui-smithay");
        assert!(create(&path, &other_crate).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
