use super::{App, Message, Mode, Panel, Update, input::scroll_report};
use crate::{
    api::{
        profile::Comparison,
        ranking::{Kind, Search},
        transaction::{Action, Transaction},
    },
    editor::Editor,
};
use anyhow::{Context, Result, bail, ensure};
use crossterm::event::{KeyCode::*, KeyEvent};
use std::time::Instant;

#[derive(Default)]
pub struct Studio {
    pub transaction: Option<Transaction>,
    vector: Editor,
    text: Editor,
}

impl Studio {
    pub fn editor(&self, kind: Kind) -> &Editor {
        match kind {
            Kind::Vector => &self.vector,
            Kind::Text => &self.text,
        }
    }
    pub(super) fn edit(&mut self, kind: Kind) -> &mut Editor {
        match kind {
            Kind::Vector => &mut self.vector,
            Kind::Text => &mut self.text,
        }
    }
}

pub enum Dialog {
    Menu,
    Pick(usize),
    Search(Kind),
    Review(Box<Review>),
    Waiting,
    Report((usize, u16)),
    Pending((usize, u16)),
}

pub struct Review {
    pub text: String,
    pub scroll: (usize, u16),
    job: Job,
}

enum Job {
    Compare(usize, Comparison),
    Rank(Kind, Search),
    Begin(Option<String>),
    Transaction(Action),
    Forget,
}

pub struct Reply {
    peer: Option<usize>,
    transaction: Option<Transaction>,
    result: Result<String>,
    ms: u128,
}

impl App {
    pub(super) fn advanced_key(&mut self, dialog: Dialog, key: KeyEvent) {
        use Dialog::*;
        let next = match dialog {
            Menu if key.code == Esc => return,
            Menu if key.code == Char('g') => return self.open_query(),
            Menu => self.advanced_menu(key).unwrap_or_else(|e| {
                self.notice = format!("{e:#}");
                Menu
            }),
            Pick(i) => match key.code {
                Esc => Menu,
                Char('j') | Down => Pick((i + 1).min(self.states.len() - 1)),
                Char('k') | Up => Pick(i.saturating_sub(1)),
                Enter => self.compare_review(i).unwrap_or_else(|e| {
                    self.notice = format!("{e:#}");
                    Pick(i)
                }),
                _ => Pick(i),
            },
            Search(kind) => match key.code {
                Esc => Menu,
                F(5) => self.rank_review(kind).unwrap_or_else(|e| {
                    self.notice = format!("{e:#}");
                    Search(kind)
                }),
                _ => {
                    if let Err(e) = self.current().advanced.edit(kind).key(key) {
                        self.notice = e.to_string();
                    }
                    Search(kind)
                }
            },
            Review(mut review) => match key.code {
                Esc | Char('n') => match review.job {
                    Job::Rank(k, _) => Search(k),
                    Job::Compare(i, _) => Pick(i),
                    _ => Menu,
                },
                Char('y') => return self.launch_advanced(review.job),
                _ => {
                    scroll_report(key.code, &mut review.scroll);
                    Review(review)
                }
            },
            Waiting if key.code == Esc => return,
            Waiting => Waiting,
            Pending(_) | Report(_) if key.code == Esc => Menu,
            Pending(mut scroll) => {
                scroll_report(key.code, &mut scroll);
                Pending(scroll)
            }
            Report(mut scroll) => {
                scroll_report(key.code, &mut scroll);
                Report(scroll)
            }
        };
        self.mode = Mode::Advanced(next);
    }

    fn advanced_review(&self, job: Job, text: String) -> Result<Dialog> {
        let node = self.node();
        ensure!(
            !node.readonly && !self.state().busy,
            "Choose an idle writable profile"
        );
        let text = format!("{} · {}\n{text}", node.name, node.url);
        ensure!(
            text.lines().all(|line| line.len() <= 60 * 1024),
            "Split long lines before review (60 KiB maximum)"
        );
        Ok(Dialog::Review(Box::new(Review {
            text,
            scroll: (0, 0),
            job,
        })))
    }

    fn compare_review(&self, i: usize) -> Result<Dialog> {
        let peer = &self.workspace.config.nodes[i];
        let other = &self.states[i];
        ensure!(
            peer.url != self.node().url
                && !peer.readonly
                && !other.busy
                && !other.query.signed
                && other.advanced.transaction.is_none(),
            "Choose another idle unsigned writable profile"
        );
        let draft = self.state().query.draft();
        let comparison = Comparison::prepare(&draft.query, draft.variables()?)?;
        let text = format!(
            "{} · {}\nUnsigned HTTP · compare both profiles\n{}",
            peer.name,
            peer.url,
            comparison.preview()
        );
        self.advanced_review(Job::Compare(i, comparison), text)
    }

    fn rank_review(&self, kind: Kind) -> Result<Dialog> {
        let search = Search::parse(kind, &self.state().advanced.editor(kind).text())?;
        let text = format!("Unsigned HTTP · ranked search\n{}", search.preview());
        self.advanced_review(Job::Rank(kind, search), text)
    }

    fn advanced_menu(&self, key: KeyEvent) -> Result<Dialog> {
        let state = self.state();
        if let Some(tx) = &state.advanced.transaction {
            let (job, text) = match key.code {
                Char('p') => return Ok(Dialog::Pending((0, 0))),
                Char('o') => (
                    Job::Transaction(Action::Inspect),
                    "Check outcome · GET only".into(),
                ),
                Char('f') if tx.locked() => (
                    Job::Forget,
                    concat!(
                        "Forget local tracking ONLY? This does not roll back.\n",
                        "Record the ID and verify data on the original node first."
                    )
                    .into(),
                ),
                Char('r') if !tx.locked() => {
                    let draft = state.query.draft();
                    let variables = draft.variables()?;
                    let statement = tx.prepare(draft.query, variables)?;
                    let text = format!("Run inside transaction\n{}", statement.preview());
                    (Job::Transaction(Action::Run(statement)), text)
                }
                Char('c') if tx.can_commit() => (
                    Job::Transaction(Action::Commit),
                    format!("Commit once · pending requests\n{}", tx.pending()),
                ),
                Char('d') if !tx.locked() => (
                    Job::Transaction(Action::Discard),
                    format!("Discard transaction · pending requests\n{}", tx.pending()),
                ),
                _ => bail!("Use the transaction controls shown"),
            };
            return self.advanced_review(job, format!("{}\n{text}", tx.label()));
        }
        if key.code == Char('b') {
            let alias = if state.query.signed {
                Some(
                    state
                        .identity
                        .clone()
                        .context("Signed mode · select an alias first")?,
                )
            } else {
                None
            };
            let actor = alias.as_ref().map_or_else(
                || "Unsigned HTTP".to_string(),
                |a| format!("Signed · {a} · 15 minute authorization"),
            );
            let text = format!(
                "{actor}\nBegin a read/write transaction?\n\
                 Only F12 → r uses this transaction. Finish before quitting."
            );
            return self.advanced_review(Job::Begin(alias), text);
        }
        ensure!(
            !state.query.signed,
            "Analysis is unsigned · g then F8 to switch explicitly"
        );
        match key.code {
            Char('v') => Ok(Dialog::Search(Kind::Vector)),
            Char('t') => Ok(Dialog::Search(Kind::Text)),
            Char('p') => {
                ensure!(
                    self.states.len() > 1,
                    "Add a second writable profile to compare"
                );
                Ok(Dialog::Pick((self.selected + 1) % self.states.len()))
            }
            _ => Ok(Dialog::Menu),
        }
    }

    fn launch_advanced(&mut self, job: Job) {
        if matches!(job, Job::Forget) {
            self.current().advanced.transaction = None;
            self.notice = "Tracking removed · server outcome unchanged".into();
            self.mode = Mode::Advanced(Dialog::Menu);
            return;
        }
        let peer = if let Job::Compare(i, _) = &job {
            let state = &mut self.states[*i];
            state.busy = true;
            Some((state.id, self.workspace.config.nodes[*i].clone()))
        } else {
            None
        };
        let node = self.node().clone();
        let (client, tx, binary) = (
            self.client.clone(),
            self.tx.clone(),
            self.workspace.config.binary.clone(),
        );
        let state = self.current();
        let id = state.id;
        let mut transaction = state.advanced.transaction.take();
        state.busy = true;
        state.show("Advanced Query Studio".into(), "Running…".into());
        self.panel = Panel::Detail;
        self.mode = Mode::Advanced(Dialog::Waiting);
        tokio::spawn(async move {
            let now = Instant::now();
            let peer_id = peer.as_ref().map(|p| p.0);
            let result = async {
                match job {
                    Job::Compare(_, comparison) => comparison.run(&client, &[node, peer.unwrap().1]).await,
                    Job::Rank(_, search) => search.run(&client, &node).await,
                    Job::Begin(alias) => {
                        let opened = Transaction::begin(&client, node, &binary, alias).await?;
                        let text = format!(
                            "Transaction opened\n{}\nEsc → g edit draft · F12 → r review inside transaction",
                            opened.label()
                        );
                        transaction = Some(opened);
                        Ok(text)
                    }
                    Job::Transaction(action) => {
                        let current = transaction.as_mut().context("Missing transaction")?;
                        let (closed, report) = current.apply(&client, action).await?;
                        let label = current.label();
                        if closed {
                            transaction = None;
                        }
                        Ok(format!("{report}\n{label}"))
                    }
                    Job::Forget => unreachable!(),
                }
            }.await;
            let reply = Reply {
                peer: peer_id,
                transaction,
                result,
                ms: now.elapsed().as_millis(),
            };
            let _ = tx
                .send(Message(id, Update::Advanced(Box::new(reply))))
                .await;
        });
    }

    pub(super) fn advanced_received(&mut self, index: usize, reply: Reply) {
        if let Some(id) = reply.peer
            && let Some(peer) = self.states.iter_mut().find(|s| s.id == id)
        {
            peer.busy = false;
        }
        let state = &mut self.states[index];
        state.busy = false;
        state.advanced.transaction = reply.transaction;
        state.log(format!("Query Studio · {} ms", reply.ms));
        state.output = reply.result.unwrap_or_else(|e| format!("{e:#}"));
        if self.selected == index && matches!(self.mode, Mode::Advanced(Dialog::Waiting)) {
            self.mode = Mode::Advanced(Dialog::Report((0, 0)));
        }
    }
}
