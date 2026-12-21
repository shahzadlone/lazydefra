use std::{net::UdpSocket, path::PathBuf, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
use reqwest::Client;
use serde::Deserialize;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

use super::{Scenario, Storage, Topology};
use crate::{
    api::network,
    config::Node,
    process::{self, Event, hub},
};

pub(super) struct Cluster {
    pub nodes: Vec<Node>,
    pub addresses: Vec<String>,
    binary: String,
    root: tempfile::TempDir,
    probe: Option<JoinHandle<Option<String>>>,
    children: Vec<Child>,
    hub: Option<Child>,
}

enum Service {
    Node(Node),
    Hub(PathBuf, u16),
}

struct Child {
    stop: Option<oneshot::Sender<()>>,
    ready: oneshot::Receiver<String>,
    task: JoinHandle<()>,
}

impl Child {
    fn launch(binary: &str, service: Service) -> Self {
        let binary = binary.to_owned();
        let (stop, stopped) = oneshot::channel();
        let (announce, ready) = oneshot::channel();
        let task = tokio::spawn(async move {
            let (events, mut rx) = mpsc::channel(128);
            let run = async {
                match &service {
                    Service::Node(node) => {
                        process::isolated(
                            node.rootdir.as_deref().expect("private node root"),
                            process::manage(&binary, node, events, stopped),
                        )
                        .await
                    }
                    Service::Hub(root, port) => {
                        process::isolated(root, hub::manage(&binary, root, *port, events, stopped))
                            .await
                    }
                }
            };
            let listen = async {
                let mut peer = None;
                while let Some(event) = rx.recv().await {
                    let Event::Log(line) = event else { continue };
                    let proof = match &service {
                        Service::Node(node) => node_ready(&line, &node.url, &mut peer),
                        Service::Hub(_, port) => hub::address(&line, *port),
                    };
                    if let Some(proof) = proof {
                        let _ = announce.send(proof);
                        break;
                    }
                }
                // Keep the supervisor's pipes flowing, never retain or forward child logs.
                while rx.recv().await.is_some() {}
            };
            tokio::join!(run, listen);
        });
        Self {
            stop: Some(stop),
            ready,
            task,
        }
    }

    async fn readiness(&mut self) -> Result<String> {
        timeout(Duration::from_secs(12), &mut self.ready)
            .await
            .context("Timed out waiting for DefraDB startup")?
            .context("DefraDB exited before readiness; check CLI support and port availability")
    }

    fn running(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| !stop.is_closed())
    }

    fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

// A vacant port is not a reservation. Both CLIs log the API URL before trying
// to listen; only this server message follows a successful bind. Also pin the
// public peer identity from the child before trusting an HTTP response.
fn node_ready(line: &str, url: &str, peer: &mut Option<String>) -> Option<String> {
    #[derive(Deserialize)]
    struct Log<'a> {
        target: &'a str,
        #[serde(borrow)]
        fields: Fields<'a>,
    }
    #[derive(Deserialize)]
    struct Fields<'a> {
        message: &'a str,
    }
    let log: Log<'_> = serde_json::from_str(line).ok()?;
    let message = log.fields.message;
    let id = match log.target {
        "cli::commands::start::p2p" => message.strip_prefix("Local peer ID: ")?,
        "cli::commands::start::server_p2p::pinc" => {
            message.strip_prefix("pinc transport initialized, peer ID: ")?
        }
        "defra_http::server" if message.strip_prefix("Providing HTTP API at ") == Some(url) => {
            return peer.take();
        }
        _ => return None,
    };
    *peer = Some(id.to_owned());
    None
}

fn loopback(address: &str, peer: &str, pinc: bool) -> bool {
    let port = if pinc {
        let Some((id, port)) = address.split_once("@127.0.0.1:") else {
            return false;
        };
        if id != peer || !network::pinc_id(id) {
            return false;
        }
        port
    } else {
        let Some((port, id)) = address
            .strip_prefix("/ip4/127.0.0.1/tcp/")
            .and_then(|a| a.split_once("/p2p/"))
        else {
            return false;
        };
        if id != peer || network::peer_id(address) != Some(peer) {
            return false;
        }
        port
    };
    matches!(port.as_bytes().first(), Some(b'1'..=b'9')) && port.parse::<u16>().is_ok()
}

impl Cluster {
    pub fn new(binary: &str) -> Result<Self> {
        let mut builder = tempfile::Builder::new();
        builder.prefix("lazydefra-playground-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let root = builder
            .tempdir()
            .map_err(|_| anyhow!("Cannot create a private playground directory"))?;
        Ok(Self {
            nodes: Vec::new(),
            addresses: Vec::new(),
            binary: binary.to_owned(),
            root,
            probe: None,
            children: Vec::new(),
            hub: None,
        })
    }

    pub async fn start(&mut self, client: &Client, scenario: &Scenario) -> Result<()> {
        let binary = self.binary.clone();
        let root = self.root.path().to_owned();
        let args = [
            "--rootdir".into(),
            root.to_str()
                .context("Playground requires a UTF-8 temporary directory")?
                .into(),
            "start".into(),
            "--help".into(),
        ];
        // Keep even the bounded CLI probe joinable if startup is cancelled.
        let probe = self.probe.insert(tokio::spawn(async move {
            timeout(
                Duration::from_secs(3),
                process::isolated(&root, process::checked(&binary, &args)),
            )
            .await
            .ok()?
            .ok()
        }));
        let result = probe.await;
        self.probe = None;
        let help =
            result?.context("Cannot inspect DefraDB start --help; check the configured binary")?;
        let has = |flag: &str| help.split_ascii_whitespace().any(|word| word == flag);
        let pinc = has("--pinc-bind-port") && has("--pinc-bind-addr");
        let mut args: Vec<String> = [
            "--no-keyring",
            "--development",
            "--no-telemetry",
            "--log-level=info",
            "--log-format=json",
            match scenario.storage {
                Storage::Memory => "--store=memory",
                Storage::Regolith => "--store=regolith",
            },
        ]
        .map(String::from)
        .into();
        ensure!(
            pinc || has("--p2paddr"),
            "DefraDB must support loopback pinc or libp2p"
        );
        // The release's default 30s replication backoff outlasts a checkpoint.
        // Only adjust the owned libp2p nodes, never a workspace process.
        if !pinc && has("--replicator-retry-intervals") {
            args.push("--replicator-retry-intervals=1,2,4".into());
        }
        if has("--workers") && has("--worker-placement") {
            args.extend(["--workers=1", "--worker-placement=unpinned"].map(String::from));
        }
        if matches!(scenario.topology, Topology::Hub) {
            ensure!(
                pinc && has("--pinc-hubs"),
                "Hub topology needs a pinc DefraDB with hub support; use star on v0.20.0"
            );
            let port = UdpSocket::bind("127.0.0.1:0")?.local_addr()?.port();
            let child = self.hub.insert(Child::launch(
                &self.binary,
                Service::Hub(self.root.path().join("hub"), port),
            ));
            let ticket = child
                .readiness()
                .await
                .context("Expected a loopback ticket from a pinc hub with --bind and --open")?;
            args.push(format!("--pinc-hubs={ticket}"));
        }
        for i in 1..=scenario.nodes {
            let name = format!("n{i}");
            let root = self.root.path().join(&name);
            std::fs::create_dir(&root).context("Cannot create a fresh node directory")?;
            let mut start_args = args.clone();
            let addr = process::loopback_endpoints(pinc, &mut start_args)?;
            let node = Node {
                rootdir: Some(root),
                name,
                url: format!("http://{addr}"),
                readonly: false,
                start_args,
            };
            let child = Child::launch(&self.binary, Service::Node(node.clone()));
            self.children.push(child);
            let child = self.children.last_mut().unwrap();
            let peer = child
                .readiness()
                .await
                .with_context(|| format!("{} startup failed", node.name))?;
            let mut advertised = network::addresses(client, &node)
                .await
                .map_err(|_| anyhow!("{}: cannot verify P2P identity", node.name))?;
            ensure!(
                advertised.len() == 1 && loopback(&advertised[0], &peer, pinc) && child.running(),
                "{}: expected the owned node's loopback P2P address",
                node.name
            );
            self.addresses.push(advertised.pop().unwrap());
            self.nodes.push(node);
        }
        ensure!(self.healthy(), "A playground process exited during startup");
        Ok(())
    }

    pub fn healthy(&self) -> bool {
        !self.nodes.is_empty()
            && self.nodes.len() == self.children.len()
            && self.children.iter().chain(&self.hub).all(Child::running)
    }

    pub async fn close(mut self) -> Result<()> {
        self.children.extend(self.hub);
        for child in &mut self.children {
            child.stop();
        }
        let mut failed = false;
        if let Some(probe) = self.probe {
            failed |= probe.await.is_err();
        }
        for child in self.children {
            failed |= child.task.await.is_err();
        }
        tokio::task::spawn_blocking(move || self.root.close())
            .await?
            .map_err(|_| anyhow!("Could not remove the private playground directory"))?;
        ensure!(!failed, "Playground process supervision failed");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcing_a_configured_endpoint_is_not_a_successful_bind() {
        let url = "http://127.0.0.1:9181";
        let mut peer = None;
        for line in [
            r#"{"fields":{"message":"Local peer ID: abc"},"target":"cli::commands::start::p2p"}"#,
            r#"{"fields":{"message":"API endpoint: http://127.0.0.1:9181"},"target":"cli::commands::start::run"}"#,
            r#"{"fields":{"message":"Starting HTTP server on 127.0.0.1:9181"},"target":"cli::commands::start::run"}"#,
            r#"{"fields":{"message":"Providing HTTP API at http://127.0.0.1:9182"},"target":"defra_http::server"}"#,
        ] {
            assert!(node_ready(line, url, &mut peer).is_none());
        }
        let bound = r#"{"fields":{"message":"Providing HTTP API at http://127.0.0.1:9181"},"target":"defra_http::server"}"#;
        assert_eq!(node_ready(bound, url, &mut peer).as_deref(), Some("abc"));
    }

    #[test]
    fn only_dial_the_childs_direct_loopback_route() {
        let id = "04.0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert!(loopback(&format!("{id}@127.0.0.1:9171"), id, true));
        assert!(!loopback(
            &format!("{id}@127.0.0.1:9171,192.0.2.1:9171"),
            id,
            true
        ));
        assert!(loopback("/ip4/127.0.0.1/tcp/9171/p2p/abc", "abc", false));
        for address in [
            "/ip4/127.0.0.1/tcp/9171/p2p/other",
            "/ip4/127.0.0.1/tcp/9171/p2p/other/p2p-circuit/p2p/abc",
            "/ip4/192.0.2.1/tcp/9171/p2p/abc",
            "/ip4/127.0.0.1/tcp/0/p2p/abc",
        ] {
            assert!(!loopback(address, "abc", false));
        }
    }
}
