use std::collections::VecDeque;

use anyhow::{Context, Result, ensure};
use crossterm::event::{Event, KeyCode::*, KeyEvent, KeyModifiers};
use serde_json::Value;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
use tui_input::{Input, backend::crossterm::EventHandler};

use super::{App, Message, Mode, Panel, State, Update};
use crate::{
    api::{
        self,
        query::{self, Kind},
    },
    editor::Editor,
    library::{Draft, Library},
    process::signed,
};

#[derive(Default)]
pub struct Workspace {
    pub operation: Editor,
    pub variables: Editor,
    pub editing_variables: bool,
    pub signed: bool,
    schema: api::Completions,
    loading: bool,
    pub schema_status: String,
    pub history: VecDeque<Draft>,
    stream: Option<JoinHandle<()>>,
    generation: u64,
    count: u64,
}

pub enum Dialog {
    Edit,
    Save(Input),
    Replace(Library, String),
    Open(Library, usize),
    History(usize),
    Review {
        kind: Kind,
        signer: Option<String>,
        query: String,
        variables: Value,
        text: String,
        scroll: (usize, u16),
    },
}

pub enum StreamEvent {
    Data(String, oneshot::Sender<()>),
    End(Result<()>),
}

impl Workspace {
    pub fn active_editor(&mut self) -> &mut Editor {
        if self.editing_variables {
            &mut self.variables
        } else {
            &mut self.operation
        }
    }

    pub(super) fn draft(&self) -> Draft {
        Draft {
            query: self.operation.text(),
            variables: self.variables.text(),
        }
    }

    fn load(&mut self, draft: &Draft) {
        self.operation.set(&draft.query);
        self.variables.set(&draft.variables);
        self.editing_variables = false;
    }

    pub(super) fn schema_received(&mut self, result: Result<api::Completions>) {
        self.loading = false;
        self.schema_status = match result {
            Ok(schema) => {
                self.schema = schema;
                format!("{} collections", self.schema.len())
            }
            Err(_) => {
                self.schema.clear();
                "Schema unavailable".into()
            }
        };
    }

    pub fn streaming(&self) -> bool {
        self.stream.is_some()
    }

    pub(super) fn stop(&mut self) {
        if let Some(task) = self.stream.take() {
            task.abort();
        }
    }
}

impl App {
    fn review_query(&self, explain: bool) -> Result<Dialog> {
        let state = self.state();
        ensure!(
            state.advanced.transaction.is_none(),
            "Transaction tracked · F12 then r to run inside it"
        );
        let node = self.node();
        let draft = state.query.draft();
        let variables = draft.variables()?;
        let (kind, query) = query::prepare(&draft.query, explain)?;
        let signer = if state.query.signed {
            let alias = state
                .identity
                .as_ref()
                .context("Signed mode · select a CLI alias in Identity first")?;
            ensure!(
                kind != Kind::Subscribe,
                "Signed subscriptions unavailable · no request sent"
            );
            signed::validate(&query, &variables)?;
            Some(alias.clone())
        } else {
            None
        };
        let transport = match &signer {
            Some(alias) => format!(
                "Signed CLI · {alias}\nArguments visible to local processes; CLI may retry."
            ),
            None => "Unsigned HTTP".into(),
        };
        let text = format!(
            "{} · {}\n{transport}\n\n{query}\n\nVariables\n{}",
            node.name,
            node.url,
            serde_json::to_string_pretty(&variables)?
        );
        Ok(Dialog::Review {
            kind,
            signer,
            query,
            variables,
            text,
            scroll: (0, 0),
        })
    }
}

fn choose(index: usize, len: usize, key: KeyEvent) -> usize {
    match key.code {
        Char('j') | Down => (index + 1).min(len - 1),
        Char('k') | Up => index.saturating_sub(1),
        Home => 0,
        End => len - 1,
        _ => index,
    }
}

impl App {
    pub(super) fn open_query(&mut self) {
        self.mode = Mode::Query(Dialog::Edit);
        let state = self.current();
        if state.query.loading {
            return;
        }
        state.query.loading = true;
        state.query.schema_status = "Loading schema…".into();
        let id = state.id;
        let (tx, client, node) = (self.tx.clone(), self.client.clone(), self.node().clone());
        tokio::spawn(async move {
            let result = api::completions(&client, &node).await;
            let _ = tx.send(Message(id, Update::Schema(result))).await;
        });
    }

    pub(super) fn query_key(&mut self, dialog: Dialog, key: KeyEvent) {
        match self.dialog(dialog, key) {
            Ok(Some(next)) => self.mode = Mode::Query(next),
            Ok(None) => (),
            Err(e) => {
                self.notice = format!("{e:#}");
                self.mode = Mode::Query(Dialog::Edit);
            }
        }
    }

    fn dialog(&mut self, dialog: Dialog, key: KeyEvent) -> Result<Option<Dialog>> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let next = match dialog {
            Dialog::Edit => match (key.code, ctrl) {
                (Esc, _) => return Ok(None),
                (F(2), _) => {
                    let q = &mut self.current().query;
                    q.editing_variables = !q.editing_variables;
                    Dialog::Edit
                }
                (F(3), _) | (Char('o'), true) => {
                    let library = Library::load(&self.workspace.path)?;
                    ensure!(!library.entries.is_empty(), "No saved queries · F4 to save");
                    Dialog::Open(library, 0)
                }
                (F(4), _) | (Char('s'), true) => Dialog::Save(Input::default()),
                (F(5), _) | (Char('r'), true) => self.review_query(false)?,
                (F(6), _) | (Char('e'), true) => self.review_query(true)?,
                (F(12), _) => {
                    self.mode = Mode::Advanced(super::advanced::Dialog::Menu);
                    return Ok(None);
                }
                (F(8), _) => {
                    ensure!(
                        self.state().advanced.transaction.is_none(),
                        "Finish the transaction before switching signing mode"
                    );
                    self.current().query.signed ^= true;
                    if self.state().query.signed && self.state().identity.is_none() {
                        self.notice = format!(
                            "Signed mode · Esc then {} i to select an alias",
                            self.workspace.config.bindings.key('I')
                        );
                    }
                    Dialog::Edit
                }
                (F(7), _) => {
                    ensure!(
                        !self.state().query.history.is_empty(),
                        "No GraphQL history on this node"
                    );
                    Dialog::History(0)
                }
                (Tab | BackTab, _) => {
                    let q = &mut self.current().query;
                    if !q.editing_variables {
                        self.notice = q
                            .operation
                            .complete(&q.schema, key.code == BackTab)
                            .unwrap_or_else(|| "No completion".into());
                    }
                    Dialog::Edit
                }
                _ => {
                    self.current().query.active_editor().key(key)?;
                    Dialog::Edit
                }
            },
            Dialog::Save(mut name) => match key.code {
                Esc => Dialog::Edit,
                Enter => {
                    let library = Library::load(&self.workspace.path)?;
                    let name = name.value().trim().to_owned();
                    if library.entries.contains_key(&name) {
                        Dialog::Replace(library, name)
                    } else {
                        self.save_query(library, name)?
                    }
                }
                _ => {
                    name.handle_event(&Event::Key(key));
                    Dialog::Save(name)
                }
            },
            Dialog::Replace(library, name) => match key.code {
                Char('y') => self.save_query(library, name)?,
                Esc | Char('n') => Dialog::Edit,
                _ => Dialog::Replace(library, name),
            },
            Dialog::Open(library, index) => match key.code {
                Esc => Dialog::Edit,
                Enter => {
                    let (_, draft) = library.entries.iter().nth(index).unwrap();
                    self.current().query.load(draft);
                    Dialog::Edit
                }
                _ => {
                    let index = choose(index, library.entries.len(), key);
                    Dialog::Open(library, index)
                }
            },
            Dialog::History(index) => match key.code {
                Esc => Dialog::Edit,
                Enter => {
                    let q = &mut self.current().query;
                    let draft = &q.history[index];
                    q.operation.set(&draft.query);
                    q.variables.set(&draft.variables);
                    q.editing_variables = false;
                    Dialog::Edit
                }
                _ => Dialog::History(choose(index, self.state().query.history.len(), key)),
            },
            Dialog::Review {
                kind,
                signer,
                query,
                variables,
                text,
                mut scroll,
            } => {
                match key.code {
                    Esc | Char('n') => return Ok(Some(Dialog::Edit)),
                    Char('y') => {
                        self.submit_query(kind, signer, query, variables);
                        return Ok(None);
                    }
                    Down | Char('j') | PageDown => {
                        scroll.0 = (scroll.0 + if key.code == PageDown { 10 } else { 1 })
                            .min(text.lines().count() - 1)
                    }
                    Up | Char('k') | PageUp => {
                        scroll.0 = scroll
                            .0
                            .saturating_sub(if key.code == PageUp { 10 } else { 1 })
                    }
                    Left | Char('h') => scroll.1 = scroll.1.saturating_sub(8),
                    Right | Char('l') => scroll.1 = scroll.1.saturating_add(8),
                    Home => scroll = (0, 0),
                    _ => (),
                }
                Dialog::Review {
                    kind,
                    signer,
                    query,
                    variables,
                    text,
                    scroll,
                }
            }
        };
        Ok(Some(next))
    }

    fn save_query(&mut self, library: Library, name: String) -> Result<Dialog> {
        library.save(name, self.state().query.draft())?;
        self.notice = "Saved query and variables · F3 to open".into();
        Ok(Dialog::Edit)
    }

    fn submit_query(
        &mut self,
        kind: Kind,
        signer: Option<String>,
        query: String,
        variables: Value,
    ) {
        let (client, node) = (self.client.clone(), self.node().clone());
        let q = &mut self.current().query;
        let draft = q.draft();
        if q.history.front() != Some(&draft) {
            if q.history.len() == 50 {
                q.history.pop_back();
            }
            q.history.push_front(draft);
        }
        if let Some(alias) = signer {
            let binary = self.workspace.config.binary.clone();
            self.execute(format!("Signed GraphQL · {alias}"), async move {
                signed::query(&binary, &node, &alias, &query, &variables).await
            });
            return;
        }
        if kind != Kind::Subscribe {
            let title = if kind == Kind::Explain {
                "Explain"
            } else {
                "GraphQL"
            };
            self.execute(title.into(), async move {
                query::run(&client, &node, &query, &variables).await
            });
            return;
        }
        self.panel = Panel::Detail;
        let tx = self.tx.clone();
        let state = self.current();
        state.show(
            "Subscription · connecting".into(),
            "Opening event stream…".into(),
        );
        state.busy = true;
        state.query.generation += 1;
        state.query.count = 0;
        let (token, id) = (state.query.generation, state.id);
        state.query.stream = Some(tokio::spawn(async move {
            let (send, mut receive) = mpsc::channel(1);
            let forward = async {
                while let Some(data) = receive.recv().await {
                    // Don't fill the shared UI queue with large event payloads.
                    let (ack, received) = oneshot::channel();
                    if tx
                        .send(Message(
                            id,
                            Update::Subscription(token, StreamEvent::Data(data, ack)),
                        ))
                        .await
                        .is_err()
                        || received.await.is_err()
                    {
                        break;
                    }
                }
            };
            let (result, ()) = tokio::join!(
                query::subscribe(&client, &node, &query, &variables, send),
                forward
            );
            let _ = tx
                .send(Message(
                    id,
                    Update::Subscription(token, StreamEvent::End(result)),
                ))
                .await;
        }));
    }

    pub(super) fn cancel_subscription(&mut self) {
        let state = self.current();
        state.query.stop();
        state.finish_stream("cancelled");
        self.open_query();
    }
}

impl State {
    fn finish_stream(&mut self, status: &str) {
        self.busy = false;
        self.title = format!("Subscription · {status} · {} events", self.query.count);
        self.log(self.title.clone());
        if self.query.count == 0 {
            self.output = "No events received".into();
        }
    }

    pub(super) fn subscription_event(&mut self, token: u64, event: StreamEvent) {
        // An aborted task may already have queued messages for this same profile.
        if !self.query.streaming() || token != self.query.generation {
            return;
        }
        match event {
            StreamEvent::Data(text, ack) => {
                if text.is_empty() {
                    self.show("Subscription · live".into(), "Waiting for events…".into());
                    self.log("Subscription · connected".into());
                } else {
                    self.query.count += 1;
                    self.show(
                        format!("Subscription · live · event {}", self.query.count),
                        text,
                    );
                }
                let _ = ack.send(());
            }
            StreamEvent::End(result) => {
                self.query.stream = None;
                if let Err(e) = result {
                    self.finish_stream("failed");
                    self.output = format!("{e:#}");
                    self.scroll = (0, 0);
                } else {
                    self.finish_stream("ended");
                }
            }
        }
    }
}
