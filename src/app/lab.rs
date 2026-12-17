use super::*;
use crate::api::network::{self, Action, Action::*};
use crossterm::event::{Event, KeyCode::*, KeyEvent};
use tui_input::backend::crossterm::EventHandler;

#[derive(Default)]
pub struct Hub {
    pub(super) child: Option<Child>,
    pub address: Option<String>,
    pub status: String,
}

impl Hub {
    pub fn running(&self) -> bool {
        self.child.is_some()
    }
    pub(super) fn receive(&mut self, event: process::Event, port: u16) {
        match event {
            process::Event::Started(_) => self.status = "Waiting for hub address…".into(),
            process::Event::Log(line) => {
                if let Some(address) = process::hub::address(&line, port) {
                    self.address = Some(address);
                    self.status = format!("Ready · 127.0.0.1:{port}");
                } else if self.address.is_none() && !line.is_empty() {
                    self.status = line;
                }
            }
            process::Event::Exited(reason) => {
                self.status = if self.address.is_none()
                    && self.child.as_ref().is_some_and(|c| c.stop.is_some())
                {
                    format!(
                        "Start failed · requires pinc CLI · {reason} · {}",
                        self.status
                    )
                } else {
                    format!("Stopped · {reason}")
                };
                self.address = None;
                self.child = None;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Change(Action),
    Compare,
}

impl Task {
    pub fn title(self) -> &'static str {
        match self {
            Self::Compare => "Compare document heads",
            Self::Change(action) => match action {
                Connect => "Connect peer",
                Disconnect => "Disconnect peer",
                Subscribe => "Subscribe collection",
                Unsubscribe => "Unsubscribe collection",
                SubscribeDoc => "Subscribe document",
                UnsubscribeDoc => "Unsubscribe document",
                SyncDoc => "Sync document from peers",
                AddReplicator => "Push collection to replicator",
                RemoveReplicator => "Remove collection from replicator",
            },
        }
    }
    pub fn target(self) -> Option<&'static str> {
        match self {
            Self::Change(Subscribe | Unsubscribe) => None,
            Self::Change(Connect | Disconnect | AddReplicator) => Some("Peer address or @profile"),
            Self::Change(RemoveReplicator) => Some("Replicator ID or @profile"),
            Self::Compare => Some("Document IDs · up to 10, comma-separated"),
            _ => Some("Document ID"),
        }
    }
    pub fn collection(self) -> bool {
        !matches!(
            self,
            Self::Change(Connect | Disconnect | SubscribeDoc | UnsubscribeDoc)
        )
    }
    fn peer(self) -> bool {
        matches!(
            self,
            Self::Change(Connect | Disconnect | AddReplicator | RemoveReplicator)
        )
    }
}

pub struct Form {
    pub task: Task,
    pub target: Input,
    pub collection: Input,
    pub second: bool,
}
impl Form {
    pub fn active(&mut self) -> &mut Input {
        if self.second || self.task.target().is_none() {
            &mut self.collection
        } else {
            &mut self.target
        }
    }
}

pub enum Dialog {
    Menu,
    Map(Box<topology::Map>),
    Hub(bool),
    Form(Form),
    Resolving(Form),
    Review {
        form: Form,
        text: String,
        scroll: u16,
    },
}

impl App {
    fn hub_action(&mut self, start: bool) {
        if !start {
            if let Some(stop) = self.hub.child.as_mut().and_then(|c| c.stop.take()) {
                self.hub.address = None;
                self.hub.status = "Stopping…".into();
                let _ = stop.send(());
            }
            return;
        }
        let config = self.workspace.config.hub.as_ref().unwrap();
        let (binary, root, port) = (
            self.workspace.config.binary.clone(),
            config.rootdir.clone(),
            config.port,
        );
        let (stop, stopped) = oneshot::channel();
        let (events, mut incoming) = mpsc::channel(32);
        let tx = self.tx.clone();
        let task = tokio::spawn(async move {
            let forward = async move {
                while let Some(event) = incoming.recv().await {
                    if tx.send(Message(0, Update::Hub(event))).await.is_err() {
                        break;
                    }
                }
            };
            tokio::join!(
                process::hub::manage(&binary, &root, port, events, stopped),
                forward
            );
        });
        self.hub.status = "Starting…".into();
        self.hub.child = Some(Child {
            stop: Some(stop),
            task,
        });
    }

    pub(super) fn open_lab_form(&mut self, task: Task) {
        let state = self.state();
        let explorer = state
            .explorer
            .as_ref()
            .filter(|_| self.panel == Panel::Detail);
        let collection = explorer
            .map(|ex| ex.collection.as_str())
            .or_else(|| {
                state
                    .collections
                    .items
                    .get(state.collections.index)
                    .map(|it| it.name.as_str())
            })
            .unwrap_or_default();
        let target = if task.peer() {
            ""
        } else {
            explorer.and_then(Explorer::id).unwrap_or_default()
        };
        self.mode = Mode::Lab(Dialog::Form(Form {
            task,
            target: target.into(),
            collection: collection.into(),
            second: false,
        }));
    }

    pub(super) fn lab_blocked(&self, key: char) -> Option<&'static str> {
        match key {
            _ if self.state().busy => Some("Wait for the active request"),
            'h' if self.workspace.config.hub.is_none() => {
                Some("No [hub] configured · see examples/replication.toml")
            }
            'h' if self.node().readonly => Some("Read-only profile · hub controls disabled"),
            't' | 'i' | 'm' => None,
            _ if self.node().readonly => Some("Read-only profile · replication changes disabled"),
            _ => None,
        }
    }

    fn lab_menu(&mut self, key: crossterm::event::KeyCode) {
        self.mode = Mode::Lab(Dialog::Menu);
        if key == Esc {
            self.mode = Mode::Browse;
            return;
        }
        if let Char(c) = key
            && let Some(reason) = self.lab_blocked(c)
        {
            self.notice = reason.into();
            return;
        }
        match key {
            Char('h') => self.mode = Mode::Lab(Dialog::Hub(!self.hub.running())),
            Char('t') => self.open_map(),
            Char('i') => {
                let client = self.client.clone();
                let node = self.node().clone();
                self.mode = Mode::Browse;
                self.execute("Replication status".into(), async move {
                    network::report(&client, &node).await
                });
            }
            Char('m') => self.open_lab_form(Task::Compare),
            Char(c) => {
                let action = match c {
                    'c' => Connect,
                    'd' => Disconnect,
                    's' => Subscribe,
                    'u' => Unsubscribe,
                    '+' => SubscribeDoc,
                    '-' => UnsubscribeDoc,
                    'y' => SyncDoc,
                    'a' => AddReplicator,
                    'r' => RemoveReplicator,
                    _ => return,
                };
                self.open_lab_form(Task::Change(action));
            }
            _ => (),
        }
    }

    pub(super) fn lab_key(&mut self, dialog: Dialog, key: KeyEvent) {
        let next = match dialog {
            Dialog::Menu => return self.lab_menu(key.code),
            Dialog::Map(map) => return self.map_key(map, key),
            Dialog::Hub(start) => match key.code {
                Char('y') => {
                    self.hub_action(start);
                    Dialog::Menu
                }
                Esc | Char('n') => Dialog::Menu,
                _ => Dialog::Hub(start),
            },
            Dialog::Form(mut form) => {
                match key.code {
                    Esc => return,
                    Enter => return self.prepare_lab(form),
                    Tab | BackTab if form.task.collection() && form.task.target().is_some() => {
                        form.second = !form.second
                    }
                    _ => {
                        form.active().handle_event(&Event::Key(key));
                    }
                }
                Dialog::Form(form)
            }
            Dialog::Resolving(form) => {
                if key.code == Esc {
                    Dialog::Form(form)
                } else {
                    Dialog::Resolving(form)
                }
            }
            Dialog::Review {
                form,
                text,
                mut scroll,
            } => {
                match key.code {
                    Char('y') => return self.submit_lab(form),
                    Esc | Char('n') => {
                        self.mode = Mode::Lab(Dialog::Form(form));
                        return;
                    }
                    Down | Char('j') => scroll = scroll.saturating_add(1),
                    Up | Char('k') => scroll = scroll.saturating_sub(1),
                    Home => scroll = 0,
                    _ => (),
                }
                Dialog::Review { form, text, scroll }
            }
        };
        self.mode = Mode::Lab(next);
    }

    fn prepare_lab(&mut self, form: Form) {
        let target = form.target.value().trim();
        if form.task.peer()
            && let Some(name) = target.strip_prefix('@')
        {
            let Some(peer) = self
                .workspace
                .config
                .nodes
                .iter()
                .find(|n| n.name == name && n.url != self.node().url)
            else {
                self.notice = "Choose another workspace profile, e.g. @beta".into();
                self.mode = Mode::Lab(Dialog::Form(form));
                return;
            };
            self.resolution += 1;
            let (tx, id, token, client, peer) = (
                self.tx.clone(),
                self.state().id,
                self.resolution,
                self.client.clone(),
                peer.clone(),
            );
            tokio::spawn(async move {
                let result = network::addresses(&client, &peer)
                    .await
                    .and_then(|addresses| {
                        addresses
                            .into_iter()
                            .next()
                            .context("No P2P address advertised")
                    });
                let _ = tx.send(Message(id, Update::Resolved(token, result))).await;
            });
            self.mode = Mode::Lab(Dialog::Resolving(form));
            return;
        }
        let collection = form.collection.value().trim();
        if let Task::Change(action) = form.task
            && let Err(e) = network::validate(action, target, collection)
        {
            self.notice = e.to_string();
            self.mode = Mode::Lab(Dialog::Form(form));
            return;
        }
        let mut text = format!(
            "{} · {}\n{}\n",
            self.node().name,
            self.node().url,
            form.task.title()
        );
        if form.task.collection() {
            text.push_str(&format!("Collection: {collection}\n"));
        }
        if form.task.target().is_some() {
            text.push_str(&format!("Target: {target}\n"));
        }
        match form.task {
            Task::Compare => {
                let count = match api::heads::sample(collection, target) {
                    Ok(ids) => ids.len(),
                    Err(error) => {
                        self.notice = error.to_string();
                        self.mode = Mode::Lab(Dialog::Form(form));
                        return;
                    }
                };
                if count == 1 {
                    text.push_str("Read this ID from all workspace endpoints:\n");
                } else {
                    text.push_str(&format!("Read {count} IDs from all workspace endpoints:\n"));
                }
                for node in &self.workspace.config.nodes {
                    text.push_str(&format!("{} · {}\n", node.name, node.url));
                }
            }
            Task::Change(AddReplicator) => text.push_str("Shares collection data with this peer."),
            _ => (),
        }
        self.mode = Mode::Lab(Dialog::Review {
            form,
            text,
            scroll: 0,
        });
    }

    pub(super) fn resolved(&mut self, token: u64, result: Result<String>) {
        if token != self.resolution || !matches!(self.mode, Mode::Lab(Dialog::Resolving(_))) {
            return;
        }
        let Mode::Lab(Dialog::Resolving(mut form)) =
            std::mem::replace(&mut self.mode, Mode::Browse)
        else {
            unreachable!()
        };
        match result {
            Ok(address) => {
                let target = if form.task == Task::Change(RemoveReplicator) {
                    network::peer_id(&address).unwrap_or("")
                } else {
                    &address
                };
                form.target = target.into();
                self.prepare_lab(form);
            }
            Err(e) => {
                self.notice = format!("{e:#}");
                self.mode = Mode::Lab(Dialog::Form(form));
            }
        }
    }

    fn submit_lab(&mut self, form: Form) {
        let client = self.client.clone();
        let title = form.task.title().into();
        let target = form.target.value().trim().to_owned();
        let collection = form.collection.value().trim().to_owned();
        match form.task {
            Task::Compare => {
                let nodes = self.workspace.config.nodes.clone();
                self.request(title, async move {
                    api::heads::compare(&client, &nodes, &collection, &target)
                        .await
                        .map(Output::Text)
                });
            }
            Task::Change(action) => {
                let node = self.node().clone();
                self.execute(title, async move {
                    network::apply(&client, &node, action, &target, &collection).await
                });
            }
        }
    }
}
