//! Opt-in executable protocol. No workspace, editor or credential types cross this boundary.
use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::oneshot,
    time::timeout,
};

const VERSION: u8 = 1;
const LIMIT: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    extensions: Vec<Spec>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Panel,
    Command,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    None,
    Status,
    Endpoint,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub name: String,
    pub kind: Kind,
    pub access: Access,
    pub executable: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
}

pub fn load(path: &Path) -> Result<Vec<Spec>> {
    ensure!(path.is_file(), "Choose a regular extension manifest");
    let mut text = String::new();
    File::open(path)?
        .take(LIMIT as u64 + 1)
        .read_to_string(&mut text)?;
    ensure!(text.len() <= LIMIT, "Extension manifest exceeds 64 KiB");
    let Manifest {
        version,
        mut extensions,
    } = toml::from_str(&text)
        .map_err(|_| anyhow!("Invalid extension manifest · see lazydefra(5)"))?;
    ensure!(
        version == VERSION,
        "Unsupported extension interface {version} · expected v1"
    );
    ensure!(
        (1..=32).contains(&extensions.len()),
        "Configure 1–32 extensions"
    );
    let base = std::path::absolute(path)?;
    let parent = base.parent().context("Missing manifest directory")?;
    let mut names = HashSet::new();
    for spec in &mut extensions {
        ensure!(
            (1..=40).contains(&spec.name.len())
                && spec.name.trim() == spec.name
                && spec
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
                && names.insert(&spec.name),
            "Invalid or duplicate extension name"
        );
        ensure!(
            spec.kind != Kind::Panel || spec.access != Access::Endpoint,
            "Panels cannot request endpoint access"
        );
        ensure!(
            spec.executable.file_name().is_some(),
            "Expected extension executable path"
        );
        spec.executable = parent.join(&spec.executable);
        #[cfg(windows)]
        {
            if spec.executable.extension().is_none() {
                spec.executable.set_extension("exe");
            }
            ensure!(
                spec.executable
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("exe")),
                "Windows extensions require an .exe"
            );
        }
        ensure!(
            spec.executable.is_absolute()
                && spec
                    .executable
                    .to_str()
                    .is_some_and(|s| !s.contains(char::is_control)),
            "Use a UTF-8 executable path without control characters"
        );
        ensure!(
            spec.args.len() <= 32
                && spec
                    .args
                    .iter()
                    .all(|a| a.len() <= 1024 && !a.contains(char::is_control)),
            "Expected up to 32 single-line arguments of 1024 bytes each"
        );
    }
    Ok(extensions)
}

#[derive(Serialize)]
pub struct Status {
    pub online: Option<bool>,
    pub latency_ms: Option<u128>,
    pub readonly: bool,
    pub managed: bool,
}

impl Spec {
    pub fn request(&self, status: Status, endpoint: &str) -> Result<String> {
        ensure!(
            self.kind != Kind::Command || !status.readonly,
            "Read-only profile · commands disabled"
        );
        let mut request = serde_json::json!({"version": VERSION, "kind": self.kind});
        match self.access {
            Access::None => (),
            Access::Status => request["status"] = serde_json::to_value(status)?,
            Access::Endpoint => request["endpoint"] = endpoint.into(),
        }
        let mut input = serde_json::to_string(&request)?;
        input.push('\n');
        ensure!(input.len() <= LIMIT, "Extension request exceeds 64 KiB");
        Ok(input)
    }

    pub async fn run(&self, input: String, stop: oneshot::Receiver<()>) -> Result<String> {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder
            .tempdir()
            .map_err(|_| anyhow!("Cannot create extension directory"))?;
        let mut command = Command::new(&self.executable);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .args(&self.args)
            .env_clear()
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| anyhow!("Cannot start extension · check file and permissions"))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let mut stdout = child
            .stdout
            .take()
            .expect("piped stdout")
            .take(LIMIT as u64 + 1);
        let exchange = async {
            let mut bytes = Vec::new();
            let send = async move {
                stdin.write_all(input.as_bytes()).await?;
                stdin.shutdown().await
            };
            tokio::try_join!(send, stdout.read_to_end(&mut bytes))
                .map_err(|_| anyhow!("Extension pipe failed"))?;
            ensure!(bytes.len() <= LIMIT, "Extension output exceeds 64 KiB");
            let status = child.wait().await.context("Waiting for extension")?;
            ensure!(status.success(), "Extension failed · {status}");
            decode(&bytes)
        };
        let result = tokio::select! {
            biased;
            _ = stop => Err(anyhow!("Extension cancelled")),
            result = timeout(Duration::from_secs(5), exchange) => result.unwrap_or_else(|_| Err(anyhow!("Extension timed out after 5s"))),
        };
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            // SAFETY: The unreaped direct child owns this private process group.
            unsafe {
                libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
            }
        }
        if child.id().is_some() {
            let _ = child.kill().await;
        }
        result
    }
}

fn decode(bytes: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Output {
        version: u8,
        text: String,
    }
    ensure!(
        bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{'),
        "Expected a JSON response object"
    );
    let Output { version, text } =
        serde_json::from_slice(bytes).map_err(|_| anyhow!("Invalid extension response"))?;
    ensure!(
        version == VERSION,
        "Unsupported response interface {version} · expected v1"
    );
    ensure!(
        !text.trim().is_empty()
            && !text.chars().any(|c| c != '\n'
                && (c.is_control()
                    || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))),
        "Expected nonempty plain text without terminal controls"
    );
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn rejects_extra_capabilities_and_ambiguous_manifests() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desk.toml");
        let manifest = include_str!("../examples/extensions/desk.toml");
        for invalid in [
            manifest.replace("version = 1", "version = 2"),
            manifest.replace("Direct health check", "Node pulse"),
            manifest.replace("\"status\"", "\"endpoint\""),
            manifest.replace("\"status\"", "\"documents\""),
            format!("{manifest}\nenvironment = ['HOME']"),
            format!("{manifest}\n#{}", "x".repeat(LIMIT)),
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert!(load(&path).is_err());
        }
    }

    #[test]
    fn each_access_sends_only_the_requested_fields() -> Result<()> {
        let status = |readonly| Status {
            online: None,
            latency_ms: None,
            readonly,
            managed: false,
        };
        let endpoint = "https://example.org";
        let mut specs = load(Path::new("examples/extensions/desk.toml"))?;
        let parse = |s: String| serde_json::from_str::<Value>(&s).unwrap();
        assert_eq!(
            parse(specs[0].request(status(true), endpoint)?),
            json!({"version":1,"kind":"panel","status":{"online":null,"latency_ms":null,"readonly":true,"managed":false}})
        );
        assert!(specs[1].request(status(true), endpoint).is_err());
        assert_eq!(
            parse(specs[1].request(status(false), endpoint)?),
            json!({"version":1,"kind":"command","endpoint":endpoint})
        );
        specs[0].access = Access::None;
        assert_eq!(
            parse(specs[0].request(status(false), endpoint)?),
            json!({"version":1,"kind":"panel"})
        );
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn invocation_is_private_and_arguments_are_literal() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("tools.toml");
        std::fs::write(
            &path,
            r#"
version = 1
[[extensions]]
name = "Private"
kind = "panel"
access = "none"
executable = "local tool"
args = ["one two", "$HOME"]
"#,
        )?;
        let tool = dir.path().join("local tool");
        std::fs::write(
            &tool,
            r#"#!/bin/sh
set -eu
test -z "${HOME+x}${CARGO_MANIFEST_DIR+x}"
test "$#" = 2 && test "$1" = 'one two' && test "$2" = '$HOME' || exit 1
test ! -f Cargo.toml && test ! -f tools.toml || exit 1
read -r line
echo 'ignored diagnostic' >&2
printf '{"version":1,"text":"%s"}' "$PWD"
"#,
        )?;
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700))?;
        let specs = load(&path)?;
        let (_cancel, stop) = oneshot::channel();
        let cwd = specs[0]
            .run("{\"version\":1,\"kind\":\"panel\"}\n".to_owned(), stop)
            .await?;
        assert!(Path::new(&cwd).is_absolute() && !Path::new(&cwd).exists());
        Ok(())
    }

    #[test]
    fn never_render_control_sequences_actions_or_incompatible_results() {
        for response in [
            r#"{"version":2,"text":"private"}"#,
            r#"{"version":1,"text":"private","run":"anything"}"#,
            r#"{"version":1,"text":"private\u001b[0m"}"#,
            r#"{"version":1,"text":"private","text":"other"}"#,
            r#"[1,"private"]"#,
            r#"{"version":1,"text":"private"} {}"#,
        ] {
            assert!(
                !decode(response.as_bytes())
                    .unwrap_err()
                    .to_string()
                    .contains("private")
            );
        }
    }
}
