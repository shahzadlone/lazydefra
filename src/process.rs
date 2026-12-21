pub mod backup;
pub mod encryption;
pub mod hub;
pub mod operations;
pub mod policy;
pub mod resources;
pub mod signed;

use std::ffi::OsStr;
use std::net::{SocketAddr, TcpListener};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use tokio::io::{self, AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::config::Node;

const OUTPUT_LIMIT: usize = 256 * 1024; // per stream
const LINE_LIMIT: usize = 8192;
const CLIENT_TIMEOUT: Duration = Duration::from_secs(60);

fn target(node: &Node, command: &str, args: &[String]) -> Result<Vec<String>> {
    ensure!(!node.readonly, "CLI disabled for read-only nodes");
    for arg in args {
        let flag = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        if let Some(name) = flag.strip_prefix("--") {
            ensure!(
                name.is_empty() || !("url".starts_with(name) || "rootdir".starts_with(name)),
                "--url and --rootdir are set by the selected node"
            );
        }
    }

    // Defra parses --url as SocketAddr even for clients, then supplies its own
    // scheme from config.yaml. Never silently send an HTTPS request over HTTP.
    const ADDRESS_ERROR: &str = "The Defra CLI needs an HTTP IP address (or localhost); use GraphQL/HTTP for HTTPS or DNS names";
    let url = reqwest::Url::parse(&node.url)?;
    ensure!(url.scheme() == "http", ADDRESS_ERROR);
    let host = match url.host_str().context(ADDRESS_ERROR)? {
        "localhost" => "127.0.0.1",
        host => host,
    };
    let address = format!("{host}:{}", url.port().unwrap_or(80));
    let socket: SocketAddr = address.parse().context(ADDRESS_ERROR)?;
    ensure!(socket.port() != 0, "Choose a fixed, non-zero port");
    if command == "start" {
        ensure!(node.rootdir.is_some(), "Only managed nodes can be started");
        ensure!(socket.ip().is_loopback(), "Managed nodes must use loopback");
    }

    let mut prefix = vec!["--url".into(), address];
    if let Some(root) = &node.rootdir {
        prefix.push("--rootdir".into());
        prefix.push(root.to_str().context("rootdir must be UTF-8")?.into());
    }
    prefix.push(command.into());
    Ok(prefix)
}

fn scoped_args(node: &Node, identity: Option<&str>, args: &[String]) -> Result<Vec<String>> {
    let mut command = target(node, "client", args)?;
    if let Some(name) = identity {
        operations::validate_identity(name)?;
        command.extend(["--identity-name".into(), name.to_owned()]);
    }
    command.extend_from_slice(args);
    Ok(command)
}

pub fn command_args(node: &Node, identity: Option<&str>, input: &str) -> Result<Vec<String>> {
    let words = shell_words::split(input).context("Unclosed quote in client command")?;
    let skip = usize::from(words.first().is_some_and(|word| word == "client"));
    let args = &words[skip..];
    let mut explicit = false;
    for (index, arg) in args.iter().enumerate() {
        if arg == "--identity-name" || arg.starts_with("--identity-name=") {
            ensure!(
                !explicit && identity.is_none(),
                "Identity already selected · clear it before specifying --identity-name"
            );
            let name = arg
                .strip_prefix("--identity-name=")
                .or_else(|| args.get(index + 1).map(String::as_str))
                .context("Missing identity name")?;
            operations::validate_identity(name)?;
            explicit = true;
        }
        let flag = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        ensure!(
            !matches!(
                flag,
                "--keyring-path" | "--keyring-backend" | "--no-keyring"
            ),
            "Configure the keyring outside the command prompt"
        );
        // Short boolean switches can be clustered before -i, e.g. -viKEY.
        let inline = flag
            .strip_prefix('-')
            .is_some_and(|s| s.trim_start_matches(['v', 'e', 'f']).starts_with('i'));
        ensure!(
            !inline
                && !matches!(
                    flag,
                    "--identity" | "--secret-file" | "--key-identity" | "--passphrase-file"
                ),
            "Inline keys and secret files are disabled; use --identity-name"
        );
    }

    let mut tokens = args.iter().map(String::as_str);
    loop {
        match tokens.next().context("Enter a client subcommand")? {
            "--tx" | "--identity-name" => {
                tokens.next().context("Missing client option value")?;
            }
            "--verbose" | "-v" => (),
            arg if arg.starts_with("--identity-name=") || arg.starts_with("--tx=") => (),
            "action" | "acp" | "backup" | "block" | "collection" | "document" | "dump"
            | "encrypted-index" | "index" | "lens" | "node-identity" | "p2p" | "purge"
            | "query" | "storage" | "tx" | "view" | "help" | "--help" | "-h" => break,
            _ => bail!("Expected a DefraDB client subcommand; try 'client help'"),
        }
    }
    scoped_args(node, identity, args)
}

/// Select loopback listeners for a disposable node. The release starts libp2p
/// before HTTP, so a TCP port of zero could claim the planned API port. Hold
/// the HTTP socket while choosing the second port. Neither is reserved after
/// return; callers must still verify startup. Pinc uses UDP, not TCP.
pub(crate) fn loopback_endpoints(pinc: bool, args: &mut Vec<String>) -> io::Result<SocketAddr> {
    let http = TcpListener::bind("127.0.0.1:0")?;
    if pinc {
        args.extend(["--pinc-bind-addr=127.0.0.1", "--pinc-bind-port=0"].map(String::from));
    } else {
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        args.push(format!("--p2paddr=/ip4/127.0.0.1/tcp/{port}"));
    }
    http.local_addr()
}

tokio::task_local! {
    static PLAYGROUND_ROOT: std::path::PathBuf;
}

// Scope only the disposable children, never the parent or workspace commands.
pub(crate) async fn isolated<F: Future>(root: &std::path::Path, future: F) -> F::Output {
    PLAYGROUND_ROOT.scope(root.to_owned(), future).await
}

fn spawn(
    binary: &str,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Result<(Child, ChildStdout, ChildStderr)> {
    let mut command = Command::new(binary);
    let _ = PLAYGROUND_ROOT.try_with(|root| {
        for (name, _) in std::env::vars_os() {
            if name
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("DEFRA_")
            {
                command.env_remove(name);
            }
        }
        command
            .env_remove("RUST_LOG")
            .env("DEFRA_SECRET_FILE", root.join(".env"))
            .env("DEFRA_NO_KEYRING", "true")
            .env("DEFRA_NO_TELEMETRY", "true")
            .env("DEFRA_DEVELOPMENT", "true");
    });
    let mut child = command
        .args(args)
        .env("DEFRA_NO_LOG_COLOR", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("Cannot launch {binary}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    Ok((child, stdout, stderr))
}

async fn capture(mut pipe: impl AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut pipe)
        .take(OUTPUT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() > OUTPUT_LIMIT {
        bytes.truncate(OUTPUT_LIMIT);
        bytes.extend_from_slice(b"\n[output truncated]");
        // Keep draining so a large result cannot stall or break the command.
        io::copy(&mut pipe, &mut io::sink()).await?;
    }
    Ok(bytes)
}

async fn output(binary: &str, args: &[String]) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    let (mut child, stdout, stderr) = spawn(binary, args)?;
    Ok(timeout(CLIENT_TIMEOUT, async {
        tokio::try_join!(child.wait(), capture(stdout), capture(stderr))
    })
    .await
    .context("CLI timed out after 60s; check the node before repeating a write")??)
}

// Only the configured CLI touches the keyring. Never use the ordinary CLI
// display/error path for token output or resolve the alias again mid-flight.
pub(crate) async fn transaction_auth(
    binary: &str,
    node: &Node,
    alias: &str,
) -> Result<reqwest::header::HeaderValue> {
    use reqwest::header::HeaderValue;
    ensure!(!node.readonly, "Transactions disabled on read-only nodes");
    let url = reqwest::Url::parse(&node.url)?;
    ensure!(
        url.scheme() == "https"
            || matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        "Signed transactions require HTTPS or loopback"
    );
    operations::validate_identity(alias)?;
    let mut args = Vec::new();
    if let Some(root) = &node.rootdir {
        args.extend([
            "--rootdir".into(),
            root.to_str().context("Invalid root path")?.into(),
        ]);
    }
    args.extend(
        [
            "identity",
            "token",
            "--name",
            alias,
            "--audience",
            &node.url,
            "--token-lifetime",
            "15m",
        ]
        .map(String::from),
    );
    let (status, out, _) = output(binary, &args).await?;
    let token = out.trim_ascii();
    const ERROR: &str = "Cannot sign transaction · check alias and CLI identity token support";
    ensure!(
        status.success()
            && !token.is_empty()
            && token.len() <= 16 * 1024
            && token.iter().all(u8::is_ascii_graphic),
        ERROR
    );
    let mut value = HeaderValue::from_bytes(&[b"Bearer ", token].concat()).context(ERROR)?;
    value.set_sensitive(true);
    Ok(value)
}

// Typed operations must not interpret cropped JSON or a partial key listing.
pub(super) async fn checked(binary: &str, args: &[String]) -> Result<String> {
    let (status, out, err) = output(binary, args).await?;
    ensure!(
        out.len() <= OUTPUT_LIMIT && err.len() <= OUTPUT_LIMIT,
        "CLI output exceeds 256 KiB"
    );
    if !status.success() {
        let mut message = String::from_utf8_lossy(&err).into_owned();
        message.retain(|c| !c.is_control() || matches!(c, '\n' | '\t'));
        bail!("{status}: {}", message.trim());
    }
    Ok(String::from_utf8(out)?)
}

pub async fn run(binary: &str, args: &[String]) -> Result<String> {
    let (status, out, err) = output(binary, args).await?;
    let mut message = status.to_string();
    for (label, bytes) in [("stdout", out), ("stderr", err)] {
        if !bytes.is_empty() {
            message.push('\n');
            message.push_str(label);
            message.push_str(":\n");
            message.push_str(String::from_utf8_lossy(&bytes).trim_end_matches(['\r', '\n']));
        }
    }
    message.retain(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'));
    ensure!(status.success(), message);
    Ok(message)
}

#[derive(Debug)]
pub enum Event {
    Log(String),
    Started(Option<resources::Source>),
    Exited(String),
}

enum Stream {
    Node,
    HubStdout(u16),
    HubLog,
}

async fn log_lines(
    pipe: impl AsyncRead + Unpin,
    events: &mpsc::Sender<Event>,
    mut stream: Stream,
) -> io::Result<()> {
    let mut reader = BufReader::new(pipe);
    let mut line = Vec::new();
    let mut discarding = false;
    loop {
        line.clear();
        let count = (&mut reader)
            .take(LINE_LIMIT as u64 + 1)
            .read_until(b'\n', &mut line)
            .await?;
        if count == 0 {
            return Ok(());
        }
        let truncated = count > LINE_LIMIT && !line.ends_with(b"\n");
        // The hub prints one readiness ticket on stdout. Unlike ordinary logs
        // it must survive a full queue. Match before stripping control bytes.
        if !discarding
            && let Stream::HubStdout(port) = stream
            && let Ok(raw) = str::from_utf8(&line)
            && let Some(ticket) = raw.lines().next().and_then(|line| hub::address(line, port))
        {
            if events.send(Event::Log(ticket)).await.is_err() {
                return Ok(());
            }
            stream = Stream::HubLog;
        } else if !discarding && let Ok(slot) = events.try_reserve() {
            // Backpressure from a busy TUI must not block the database on its pipes.
            line.truncate(LINE_LIMIT);
            let text = String::from_utf8_lossy(&line);
            let mut text = match stream {
                Stream::Node => text.into_owned(),
                // No sanitized or stderr line may masquerade as a ticket.
                _ => format!("hub: {text}"),
            };
            text.retain(|ch| !ch.is_control() || ch == '\t');
            if truncated {
                text.push_str(" [line truncated]");
            }
            slot.send(Event::Log(text));
        }
        discarding = truncated;
    }
}

async fn terminate(child: &mut Child) -> Result<ExitStatus> {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: this is our own positive child PID, not a process group. We
        // have exclusive access to wait, so the PID cannot be reused here.
        let signalled = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } == 0;
        if signalled && let Ok(status) = timeout(Duration::from_secs(5), child.wait()).await {
            return Ok(status?);
        }
    }
    child.start_kill().context("Cannot force-stop DefraDB")?;
    Ok(timeout(Duration::from_secs(1), child.wait())
        .await
        .context("Timed out reaping DefraDB after force-stop")??)
}

async fn supervise(
    launch: impl FnOnce() -> Result<(Child, ChildStdout, ChildStderr)>,
    hub_port: Option<u16>,
    events: &mpsc::Sender<Event>,
    mut stop: oneshot::Receiver<()>,
) -> Result<ExitStatus> {
    let slot = tokio::select! {
        biased;
        _ = &mut stop => bail!("Start cancelled"),
        slot = events.reserve() => slot.context("Process event receiver closed")?,
    };
    let (mut child, stdout, stderr) = launch()?;
    slot.send(Event::Started(if hub_port.is_none() {
        resources::Source::attach(&child)
    } else {
        None
    }));
    let wait = async {
        tokio::select! {
            result = child.wait() => result.context("Waiting for DefraDB"),
            _ = stop => terminate(&mut child).await,
            _ = events.closed() => terminate(&mut child).await,
        }
    };
    let (out, err) = match hub_port {
        Some(port) => (Stream::HubStdout(port), Stream::HubLog),
        None => (Stream::Node, Stream::Node),
    };
    let logs = async {
        tokio::try_join!(
            log_lines(stdout, events, out),
            log_lines(stderr, events, err)
        )
    };
    tokio::pin!(logs, wait);
    tokio::select! {
        status = &mut wait => {
            let status = status?;
            // Drain final diagnostics, but don't wait forever on inherited pipes.
            if let Ok(result) = timeout(Duration::from_millis(500), logs).await {
                result.context("Reading DefraDB logs")?;
            }
            Ok(status)
        }
        result = &mut logs => {
            result.context("Reading DefraDB logs")?;
            wait.await
        }
    }
}

pub async fn manage(
    binary: &str,
    node: &Node,
    events: mpsc::Sender<Event>,
    stop: oneshot::Receiver<()>,
) {
    let launch = || {
        let prefix = target(node, "start", &node.start_args)?;
        spawn(binary, prefix.iter().chain(&node.start_args))
    };
    let message = match supervise(launch, None, &events, stop).await {
        Ok(status) if status.success() => status.to_string(),
        Ok(status) => format!("{status}; see node logs"),
        Err(error) => format!("{error:#}"),
    };
    let _ = events.send(Event::Exited(message)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> Node {
        Node {
            name: "dev".into(),
            url: "http://localhost:9181".into(),
            rootdir: Some("/tmp/node data".into()),
            readonly: false,
            start_args: Vec::new(),
        }
    }

    #[test]
    fn targets_configured_node_and_preserves_quoted_data() {
        let input = r#"--identity-name 'dev user' query '{ Book(filter: {title: {_eq: "$HOME; --url"}}) { title } }'"#;
        let args = command_args(&local(), None, input).unwrap();
        assert_eq!(
            args,
            command_args(&local(), None, &format!("client {input}")).unwrap()
        );
        assert_eq!(
            args,
            [
                "--url",
                "127.0.0.1:9181",
                "--rootdir",
                "/tmp/node data",
                "client",
                "--identity-name",
                "dev user",
                "query",
                r#"{ Book(filter: {title: {_eq: "$HOME; --url"}}) { title } }"#,
            ]
        );
    }

    #[test]
    fn selected_identity_cannot_be_overridden_or_replaced_by_inline_key() {
        let args = command_args(&local(), Some("alice"), "query '{ Book { title } }'").unwrap();
        assert_eq!(&args[5..8], ["--identity-name", "alice", "query"]);
        for text in [
            "--identity-name bob collection list",
            "collection list --identity-name=bob",
            "query -ikey",
        ] {
            assert!(command_args(&local(), Some("alice"), text).is_err());
        }
        assert!(command_args(&local(), None, "--identity-name ../file collection list").is_err());
    }

    #[test]
    fn rejects_retargeting_for_clients_and_startup() {
        for flag in [
            "--u",
            "--ur=x",
            "--url",
            "--r=x",
            "--root",
            "--rootdir=/other",
        ] {
            assert!(command_args(&local(), None, &format!("collection list '{flag}'")).is_err());
            assert!(target(&local(), "start", &[flag.into()]).is_err());
        }
    }

    #[test]
    fn rejects_invalid_commands_and_inline_secrets() {
        for input in [
            "",
            "client",
            "start",
            "client keyring list",
            "client query 'unterminated",
            "collection list -i key",
            "collection list -ikey",
            "collection list -vikey",
            "query --identity key",
            "query --identity=key",
            "query --secret-file=path",
            "backup export out --passphrase-file secret",
            "backup import in --key-identity=secret",
        ] {
            assert!(command_args(&local(), None, input).is_err(), "{input}");
        }
    }

    #[test]
    fn enforces_node_scope_and_does_not_downgrade_https() {
        let mut node = local();
        node.readonly = true;
        assert!(command_args(&node, None, "purge --force").is_err());
        assert!(target(&node, "start", &[]).is_err());
        node.readonly = false;
        node.rootdir = None;
        node.url = "http://[::1]".into();
        assert!(target(&node, "start", &[]).is_err());
        assert_eq!(
            command_args(&node, None, "node-identity").unwrap(),
            ["--url", "[::1]:80", "client", "node-identity"]
        );
        for url in ["https://127.0.0.1:9181", "http://node.example:9181"] {
            node.url = url.into();
            assert!(command_args(&node, None, "node-identity").is_err());
        }
    }
}
