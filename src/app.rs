pub mod advanced;
pub mod batch;
pub mod documents;
mod explorer;
pub mod extensions;
use explorer::Output;
pub use explorer::{Explorer, ExplorerMode, View};
pub mod history;
pub(crate) mod input;
pub mod lab;
pub mod monitor;
pub mod operations;
pub mod palette;
pub mod query;
pub mod studio;
pub mod topology;
pub mod transfer;

use std::{collections::VecDeque, time::Instant};

use anyhow::{Context, Result};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
use tui_input::Input;

use crate::{
    api::{self, Item},
    config::{Node, Workspace},
    process,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Nodes,
    Collections,
    Peers,
    Detail,
    Activity,
}
pub const PANELS: [Panel; 5] = [
    Panel::Nodes,
    Panel::Collections,
    Panel::Peers,
    Panel::Detail,
    Panel::Activity,
];

pub enum Confirm {
    Execute {
        input: String,
        args: Vec<String>,
        scroll: u16,
    },
    Remove,
    Stop,
    Quit,
}
pub enum Mode {
    Browse,
    Palette(palette::Palette),
    Monitor(Box<monitor::Monitor>),
    Playground(Box<crate::playground::Dialog>),
    Studio(studio::Dialog),
    Documents(Box<documents::Dialog>),
    History(Box<history::Dialog>),
    Batch(batch::Dialog),
    Explorer(ExplorerMode),
    Help,
    Command(Input, usize),
    Query(query::Dialog),
    Advanced(advanced::Dialog),
    Transfer(Box<transfer::Dialog>),
    Extensions(extensions::Dialog),
    Lab(lab::Dialog),
    Operations(operations::Dialog),
    Add {
        fields: [Input; 3],
        index: usize,
        readonly: bool,
    },
    Confirm(Confirm),
}

pub enum Update {
    Health(Result<String>, u128),
    Lists(Result<Vec<Item>>, Option<Result<Vec<Item>>>),
    Output(Result<Output>, u128),
    Process(process::Event),
    Hub(process::Event),
    Batch(Result<String>),
    Resolved(u64, Result<String>),
    Topology(u64, Vec<api::topology::Profile>),
    Replication(u64, topology::StreamEvent),
    Monitor(u64, monitor::Report),
    Diagnostics(Result<()>),
    Prepared(u64, Option<String>, Result<operations::Prepared>),
    Schema(Result<api::Completions>),
    Advanced(Box<advanced::Reply>),
    Transfer(u64, Result<Box<api::transfer::Review>>),
    Studio(u64, Result<Box<api::studio::Review>>),
    Documents(u64, Result<Box<documents::Page>>),
    History(u64, Result<Box<history::Page>>),
    Subscription(u64, query::StreamEvent),
}

// IDs survive profile removal and are never reused, even for the same name.
pub struct Message(usize, Update);

#[derive(Default)]
pub struct Listing {
    pub items: Vec<Item>,
    pub index: usize,
    pub error: Option<String>,
    pub disabled: bool,
}

impl Listing {
    fn set(&mut self, result: Result<Vec<Item>>) {
        match result {
            Ok(items) => {
                self.index = self
                    .items
                    .get(self.index)
                    .and_then(|old| items.iter().position(|i| i.name == old.name))
                    .unwrap_or_default();
                self.items = items;
                self.error = None;
            }
            Err(e) => {
                self.items.clear();
                self.index = 0;
                self.error = Some(format!("{e:#}"));
            }
        }
    }
}

struct Child {
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

#[derive(Default)]
pub struct State {
    id: usize,
    pub health: Option<Result<String, String>>,
    pub probes: VecDeque<monitor::Probe>,
    resources: Option<process::resources::Source>,
    probing: bool,
    pub loading: bool,
    pub collections: Listing,
    pub peers: Listing,
    pub activity: VecDeque<String>,
    pub log_offset: usize,
    pub output: String,
    pub explorer: Option<Explorer>,
    pub title: String,
    pub busy: bool,
    pub scroll: (u16, u16),
    child: Option<Child>,
    history: VecDeque<String>,
    pub identity: Option<String>,
    pub query: query::Workspace,
    pub advanced: advanced::Studio,
    pub drafts: studio::Drafts,
}

impl State {
    pub fn running(&self) -> bool {
        self.child.is_some()
    }

    fn log(&mut self, line: String) {
        if self.activity.len() == 300 {
            self.activity.pop_front();
        }
        self.activity.push_back(line);
    }

    fn show(&mut self, title: String, text: String) {
        self.explorer = None;
        self.title = title;
        self.output = text;
        self.scroll = (0, 0);
    }
}

pub struct App {
    pub workspace: Workspace,
    pub states: Vec<State>,
    pub selected: usize,
    next_id: usize,
    pub panel: Panel,
    pub mode: Mode,
    pub notice: String,
    pub release: Option<String>,
    pub hub: lab::Hub,
    pub batch: batch::Batch,
    pub extensions: extensions::Extensions,
    resolution: u64,
    pending_probes: VecDeque<usize>,
    active_probes: usize,
    tx: mpsc::Sender<Message>,
    client: reqwest::Client,
}

impl App {
    pub fn new(
        workspace: Workspace,
        name: Option<&str>,
        tx: mpsc::Sender<Message>,
    ) -> Result<Self> {
        let nodes = &workspace.config.nodes;
        let selected = match name {
            Some(name) => nodes
                .iter()
                .position(|n| n.name == name)
                .with_context(|| format!("unknown node {name}"))?,
            None => 0,
        };
        let next_id = nodes.len();
        let states = (0..next_id)
            .map(|id| State {
                id,
                ..State::default()
            })
            .collect();
        Ok(Self {
            workspace,
            states,
            selected,
            next_id,
            panel: Panel::Nodes,
            mode: Mode::Browse,
            notice: String::new(),
            release: None,
            hub: lab::Hub::default(),
            batch: batch::Batch::default(),
            extensions: extensions::Extensions::default(),
            resolution: 0,
            pending_probes: VecDeque::new(),
            active_probes: 0,
            tx,
            client: api::client()?,
        })
    }

    pub fn node(&self) -> &Node {
        &self.workspace.config.nodes[self.selected]
    }
    pub fn state(&self) -> &State {
        &self.states[self.selected]
    }
    fn current(&mut self) -> &mut State {
        &mut self.states[self.selected]
    }

    pub fn probe(&mut self) {
        // A slow sweep can span several ticks. Coalesce queued and active work.
        for state in &mut self.states {
            if !state.probing {
                state.probing = true;
                self.pending_probes.push_back(state.id);
            }
        }
        self.dispatch_probes();
    }

    // Profiles are appended with increasing IDs. Removal never reorders survivors.
    fn profile_index(&self, id: usize) -> Option<usize> {
        self.states.binary_search_by_key(&id, |s| s.id).ok()
    }

    fn dispatch_probes(&mut self) {
        while self.active_probes < 8 {
            let Some(id) = self.pending_probes.pop_front() else {
                break;
            };
            let Some(index) = self.profile_index(id) else {
                continue;
            };
            self.active_probes += 1;
            let tx = self.tx.clone();
            let client = self.client.clone();
            let node = self.workspace.config.nodes[index].clone();
            tokio::spawn(async move {
                let start = Instant::now();
                let result = api::health(&client, &node).await;
                let _ = tx
                    .send(Message(
                        id,
                        Update::Health(result, start.elapsed().as_millis()),
                    ))
                    .await;
            });
        }
    }

    pub fn refresh(&mut self) {
        if self.state().loading {
            return;
        }
        self.current().loading = true;
        let (tx, client, node, id) = (
            self.tx.clone(),
            self.client.clone(),
            self.node().clone(),
            self.state().id,
        );
        let disabled = self.state().running()
            && node
                .start_args
                .iter()
                .any(|arg| matches!(arg.as_str(), "--no-p2p" | "--no-p2p=true"));
        tokio::spawn(async move {
            let (cols, peers) = tokio::join!(api::collections(&client, &node), async {
                if disabled {
                    None
                } else {
                    Some(api::peers(&client, &node).await)
                }
            });
            let _ = tx.send(Message(id, Update::Lists(cols, peers))).await;
        });
    }

    fn start(&mut self) {
        let (tx, mut node, id) = (self.tx.clone(), self.node().clone(), self.state().id);
        for arg in &mut node.start_args {
            if arg == crate::config::LOCAL_HUB {
                let ticket = self.hub.address.as_deref().expect("checked before startup");
                *arg = format!("--pinc-hubs={ticket}");
            }
        }
        let binary = self.workspace.config.binary.clone();
        let (stop, stopped) = oneshot::channel();
        let (events, mut incoming) = mpsc::channel(64);
        let task = tokio::spawn(async move {
            let forward = async move {
                while let Some(event) = incoming.recv().await {
                    if tx.send(Message(id, Update::Process(event))).await.is_err() {
                        break;
                    }
                }
            };
            tokio::join!(process::manage(&binary, &node, events, stopped), forward);
        });
        self.current().child = Some(Child {
            stop: Some(stop),
            task,
        });
        self.current().log("Starting managed node…".into());
    }

    pub async fn shutdown(&mut self) {
        self.extensions.shutdown().await;
        for state in &mut self.states {
            state.query.stop();
        }
        let children: Vec<_> = self
            .states
            .iter_mut()
            .filter_map(|s| s.child.take())
            .chain(self.hub.child.take())
            .collect();
        let tasks: Vec<_> = children
            .into_iter()
            .map(|child| {
                drop(child.stop);
                child.task
            })
            .collect();
        for task in tasks {
            let _ = task.await;
        }
    }

    pub fn receive(&mut self, Message(id, update): Message) {
        if let Update::Hub(event) = update {
            self.hub
                .receive(event, self.workspace.config.hub.as_ref().unwrap().port);
            return;
        }
        // Even deleted profiles must release their slot.
        if matches!(update, Update::Health(..)) {
            self.active_probes -= 1;
            self.dispatch_probes();
        }
        let Some(index) = self.profile_index(id) else {
            return;
        };
        let state = &mut self.states[index];
        match update {
            Update::Health(result, ms) => {
                // Initial selection already requested both lists. Don't issue a second
                // pair just because a successful metadata read won the startup race.
                let recovered = result.is_ok()
                    && match &state.health {
                        Some(previous) => previous.is_err(),
                        None => state.collections.error.is_some() || state.peers.error.is_some(),
                    };
                state.probing = false;
                if state.probes.len() == monitor::WINDOW {
                    state.probes.pop_front();
                }
                state.probes.push_back(monitor::Probe {
                    at: Instant::now(),
                    latency_ms: result.is_ok().then_some(ms),
                });
                state.health = Some(
                    result
                        .map(|s| format!("{s}  ·  {ms} ms"))
                        .map_err(|e| format!("{e:#}")),
                );
                if recovered && index == self.selected {
                    self.refresh();
                }
            }
            Update::Lists(cols, peers) => {
                state.loading = false;
                state.collections.set(cols);
                if let Some(peers) = peers {
                    state.peers.disabled = false;
                    state.peers.set(peers);
                } else {
                    state.peers = Listing {
                        disabled: true,
                        ..Listing::default()
                    };
                }
                let count = |list: &Listing| {
                    if list.disabled || list.error.is_some() {
                        "—".to_owned()
                    } else {
                        list.items.len().to_string()
                    }
                };
                let summary = format!(
                    "Collections: {} · Peers: {}",
                    count(&state.collections),
                    count(&state.peers)
                );
                state.log(summary);
            }
            Update::Output(result, ms) => {
                state.busy = false;
                let status = if result.is_ok() { "Done" } else { "Error" };
                state.log(format!("{} · {status} · {ms} ms", state.title));
                state.complete(result);
                state.scroll = (0, 0);
                if index == self.selected
                    && self.panel == Panel::Detail
                    && let Mode::Palette(palette) = &mut self.mode
                {
                    palette.filter(self.panel, state);
                }
            }
            Update::Hub(_) => unreachable!(),
            Update::Batch(result) => {
                state.busy = false;
                state.log(
                    if result.is_ok() {
                        "Workspace action · done"
                    } else {
                        "Workspace action · failed"
                    }
                    .into(),
                );
                self.batch.complete(id, result);
            }
            Update::Resolved(token, result) => self.resolved(token, result),
            Update::Topology(token, rows) => self.map_received(token, rows),
            Update::Replication(token, event) => self.replication_event(token, event),
            Update::Monitor(token, report) => self.monitor_received(token, report),
            Update::Diagnostics(result) => {
                let message = match result {
                    Ok(()) => "Saved diagnostics next to workspace".into(),
                    Err(e) => format!("Diagnostics not saved: {e}"),
                };
                state.log(message.clone());
                self.notice = message;
            }
            Update::Prepared(token, path, result) => self.prepared(token, path, result),
            Update::Schema(result) => state.query.schema_received(result),
            Update::Advanced(reply) => self.advanced_received(index, *reply),
            Update::Transfer(token, result) => self.transfer_received(index, token, result),
            Update::Studio(token, result) => self.studio_received(token, result),
            Update::Documents(token, result) => self.documents_received(token, result),
            Update::History(token, result) => self.history_received(token, result),
            Update::Subscription(token, event) => state.subscription_event(token, event),
            Update::Process(event) => match event {
                process::Event::Log(line) => state.log(line),
                process::Event::Started(source) => {
                    state.resources = source;
                    state.log("Child started; awaiting health check".into());
                    self.probe();
                }
                process::Event::Exited(reason) => {
                    state.child = None;
                    state.resources = None;
                    state.log(reason);
                    self.probe();
                }
            },
        }
    }

    fn execute(
        &mut self,
        title: String,
        job: impl Future<Output = Result<String>> + Send + 'static,
    ) {
        self.current().explorer = None;
        self.request(title, async move { job.await.map(Output::Text) });
    }

    fn request(
        &mut self,
        title: String,
        job: impl Future<Output = Result<Output>> + Send + 'static,
    ) {
        let (tx, id) = (self.tx.clone(), self.state().id);
        self.current().log(format!("{title} · running"));
        self.current().busy = true;
        let state = self.current();
        state.title = title;
        state.output = "Running…".into();
        state.scroll = (0, 0);
        self.panel = Panel::Detail;
        tokio::spawn(async move {
            let start = Instant::now();
            let result = job.await;
            let _ = tx
                .send(Message(
                    id,
                    Update::Output(result, start.elapsed().as_millis()),
                ))
                .await;
        });
    }
}
