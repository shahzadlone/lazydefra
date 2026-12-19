mod automation;
use automation::{Bindings, Groups};

use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use toml_edit::{ArrayOfTables, DocumentMut, Table, value};

const TEMPLATE: &str = r#"# LazyDefra workspace. See lazydefra(5).
format_version = 1
binary = "defradb"
refresh_seconds = 5

[[nodes]]
name = "local"
url = "http://127.0.0.1:9181"
"#;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub name: String,
    pub url: String,
    pub rootdir: Option<PathBuf>,
    #[serde(default)]
    pub readonly: bool,
    #[serde(default)]
    pub start_args: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hub {
    pub rootdir: PathBuf,
    pub port: u16,
}

pub const LOCAL_HUB: &str = "--pinc-hubs={hub}";

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Default,
    Light,
    Mono,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    format_version: Option<u64>,
    #[serde(default = "default_binary")]
    pub binary: String,
    #[serde(default = "default_refresh")]
    pub refresh_seconds: u64,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub mouse: bool,
    pub nodes: Vec<Node>,
    pub hub: Option<Hub>,
    #[serde(default)]
    pub groups: Groups,
    #[serde(default)]
    pub bindings: Bindings,
}

fn default_binary() -> String {
    "defradb".into()
}
fn default_refresh() -> u64 {
    5
}

fn home() -> Result<PathBuf> {
    let home = env::var_os("HOME").filter(|h| !h.is_empty());
    #[cfg(windows)]
    let home = home.or_else(|| env::var_os("USERPROFILE").filter(|h| !h.is_empty()));
    home.map(PathBuf::from)
        .context("set HOME or use an absolute path")
}

pub fn default_path() -> Result<PathBuf> {
    let base = match env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(path) if path.is_absolute() => path,
        _ => home()?.join(".config"),
    };
    Ok(base.join("lazydefra/config.toml"))
}

fn expand_root(root: &mut PathBuf) -> Result<()> {
    if let Ok(rest) = root.strip_prefix("~") {
        *root = home()?.join(rest);
    }
    ensure!(
        root.is_absolute()
            && !root
                .components()
                .any(|c| c == std::path::Component::ParentDir),
        "use an absolute rootdir without .."
    );
    Ok(())
}

fn parse(text: &str) -> Result<Config> {
    let mut config: Config = toml::from_str(text)?;
    if let Some(version) = config.format_version {
        ensure!(
            version == 1,
            "unsupported workspace format {version}; expected 1 or an unversioned workspace"
        );
    }
    ensure!(!config.binary.trim().is_empty(), "binary cannot be empty");
    ensure!(
        (1..=3600).contains(&config.refresh_seconds),
        "refresh_seconds must be 1..3600"
    );
    ensure!(
        !config.nodes.is_empty(),
        "configure at least one [[nodes]] entry"
    );
    let mut names = std::collections::HashSet::new();
    let mut roots = std::collections::HashSet::new();
    if let Some(hub) = &mut config.hub {
        ensure!(hub.port != 0, "choose a fixed hub UDP port");
        expand_root(&mut hub.rootdir)?;
        roots.insert(hub.rootdir.clone());
    }
    for node in &mut config.nodes {
        ensure!(
            !node.name.trim().is_empty() && !node.name.chars().any(char::is_control),
            "invalid node name"
        );
        ensure!(names.insert(&node.name), "duplicate node: {}", node.name);
        let url = reqwest::Url::parse(&node.url).context("expected an HTTP(S) origin")?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.path() == "/"
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.port() != Some(0),
            "{}: expected HTTP(S) origin without credentials or path",
            node.name
        );
        node.url = url.origin().ascii_serialization();
        if let Some(root) = &mut node.rootdir {
            ensure!(
                !node.readonly
                    && url.scheme() == "http"
                    && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
                    && url.port().is_some(),
                "{}: managed nodes need writable http://127.0.0.1:PORT or http://localhost:PORT",
                node.name
            );
            expand_root(root)?;
            if node.start_args.iter().any(|arg| arg == LOCAL_HUB) {
                ensure!(
                    config.hub.is_some(),
                    "{}: configure [hub] before using {LOCAL_HUB}",
                    node.name
                );
                ensure!(
                    !node
                        .start_args
                        .iter()
                        .any(|a| matches!(a.as_str(), "--no-p2p" | "--no-p2p=true")),
                    "{}: cannot join a hub with P2P disabled",
                    node.name
                );
            }
            ensure!(
                roots.insert(root.clone()),
                "duplicate rootdir: {}",
                root.display()
            );
        } else {
            ensure!(
                node.start_args.is_empty(),
                "{}: start_args requires rootdir",
                node.name
            );
        }
    }
    config.bindings.validate()?;
    automation::validate_groups(&config.groups, &names)?;
    Ok(config)
}

pub struct Workspace {
    pub path: PathBuf,
    pub config: Config,
    source: Option<String>,
}

impl Workspace {
    pub fn load(path: PathBuf, allow_missing: bool) -> Result<Self> {
        let source = match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(e) if allow_missing && e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let config = parse(source.as_deref().unwrap_or(TEMPLATE))
            .with_context(|| format!("invalid {}", path.display()))?;
        Ok(Self {
            path,
            config,
            source,
        })
    }

    pub fn init(path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut out =
            fs::File::create_new(path).context("cannot create config (will not overwrite)")?;
        out.write_all(TEMPLATE.as_bytes())?;
        Ok(())
    }

    /// Only explicit migration opts a legacy file out of v0.1.0 compatibility.
    pub fn migrate(path: PathBuf) -> Result<Option<PathBuf>> {
        let workspace = Self::load(path, false)?;
        if workspace.config.format_version.is_some() {
            return Ok(None);
        }
        let original = workspace
            .source
            .as_deref()
            .expect("required existing workspace");
        let (bom, body) = original.split_at(if original.starts_with('\u{feff}') {
            3
        } else {
            0
        });
        let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
        let text = format!("{bom}format_version = 1{newline}{body}");
        parse(&text)?;
        let backup = workspace.path.with_added_extension("v0.bak");
        workspace.persist(&text, Some(&backup))?;
        Ok(Some(backup))
    }

    pub fn add(&mut self, name: &str, url: &str, rootdir: &str, readonly: bool) -> Result<()> {
        let mut table = Table::new();
        table["name"] = value(name.trim());
        table["url"] = value(url.trim());
        if !rootdir.trim().is_empty() {
            table["rootdir"] = value(rootdir.trim());
            table["start_args"] = value(toml_edit::Array::from_iter(["--no-p2p"]));
        }
        if readonly {
            table["readonly"] = value(true);
        }
        self.update(|nodes| nodes.push(table))
    }

    pub fn remove(&mut self, index: usize) -> Result<()> {
        self.update(|nodes| nodes.remove(index))
    }

    fn update(&mut self, f: impl FnOnce(&mut ArrayOfTables)) -> Result<()> {
        let mut doc: DocumentMut = self.source.as_deref().unwrap_or(TEMPLATE).parse()?;
        f(doc["nodes"]
            .as_array_of_tables_mut()
            .context("use [[nodes]] tables for editing")?);
        let text = doc.to_string();
        let config = parse(&text)?;
        self.persist(&text, None)?;
        self.source = Some(text);
        self.config = config;
        Ok(())
    }

    fn persist(&self, text: &str, backup: Option<&Path>) -> Result<()> {
        let dir = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(text.as_bytes())?;
        if let Some(original) = &self.source {
            let unchanged = || -> Result<()> {
                ensure!(
                    !self.path.is_symlink() && fs::read_to_string(&self.path)? == *original,
                    "config changed or symlinked; edit manually and restart"
                );
                Ok(())
            };
            unchanged()?;
            if let Some(path) = backup {
                let mut copy = tempfile::NamedTempFile::new_in(dir)?;
                copy.write_all(original.as_bytes())?;
                copy.as_file().sync_all()?;
                copy.persist_noclobber(path).with_context(|| {
                    format!("cannot create {} (will not overwrite)", path.display())
                })?;
                unchanged()?;
            }
            tmp.persist(&self.path)?;
        } else {
            tmp.persist_noclobber(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_preserve_other_profiles_and_refuse_external_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.toml");
        let mut w = Workspace::load(path.clone(), true)?;
        w.add("beta", "https://example.org/", "", true)?;
        w.remove(0)?;
        let saved = Workspace::load(path.clone(), false)?;
        assert_eq!(saved.config.nodes[0].url, "https://example.org");
        assert!(saved.config.nodes[0].readonly);
        assert!(w.remove(0).is_err());
        fs::write(&path, TEMPLATE)?;
        assert!(w.add("gamma", "http://example.org", "", false).is_err());
        assert_eq!(fs::read_to_string(path)?, TEMPLATE);
        Ok(())
    }

    #[test]
    fn hub_requires_separate_root_and_explicit_opt_in() {
        let node = r#"[[nodes]]
name="a"
url="http://127.0.0.1:9281"
rootdir="~/a"
start_args=["--pinc-hubs={hub}"]"#;
        let hub = "[hub]\nrootdir='~/hub'\nport=19270\n";
        assert!(parse(node).is_err());
        let valid = format!("{hub}{node}");
        assert_eq!(parse(&valid).unwrap().hub.unwrap().port, 19270);
        assert!(parse(&valid.replace("~/hub", "~/a")).is_err());
        assert!(parse(&valid.replace("19270", "0")).is_err());
        assert!(parse(&valid.replace("[\"--pinc", "[\"--no-p2p\", \"--pinc")).is_err());
    }

    #[test]
    fn invalid_targets_are_not_saved() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config");
        let mut w = Workspace::load(path.clone(), true)?;
        assert!(w.add("local", "https://other", "", false).is_err());
        assert!(
            w.add("prod", "https://user:pass@example.org", "", false)
                .is_err()
        );
        assert!(w.add("bad", "http://0.0.0.0:9181", "/data", false).is_err());
        assert!(!path.exists());
        Ok(())
    }
}
