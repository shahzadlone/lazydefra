pub mod security;

use super::*;
use crate::process::{
    backup,
    operations::{self, Inspect},
};
use crossterm::event::{Event, KeyCode::*, KeyEvent};
use std::path::Path;
use tui_input::backend::crossterm::EventHandler;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Identity,
    Policy,
    Export,
    Restore,
}

pub enum Prepared {
    Names(Vec<String>),
    Restore(backup::Restore),
}
pub enum Dialog {
    Menu,
    Security(Box<security::Form>),
    Names(Vec<String>, usize),
    Input(Field, Input),
    Waiting,
    Review {
        field: Field,
        input: Input,
        snapshot: Option<backup::Restore>,
        text: String,
        scroll: u16,
    },
}

impl State {
    pub fn cli_identity(&self) -> &str {
        self.identity.as_deref().unwrap_or("CLI default")
    }
}

impl App {
    pub(super) fn operations_key(&mut self, dialog: Dialog, key: KeyEvent) {
        use Dialog::*;
        let next = match dialog {
            Security(form) => return self.security_key(form, key),
            Menu => match key.code {
                Char(c @ ('m' | 'a' | '+' | '-' | 'x')) => return self.open_security(c),
                Esc => return,
                Char('l') => return self.prepare_ops(None),
                Char('i') => Input(
                    Field::Identity,
                    self.state().identity.as_deref().unwrap_or_default().into(),
                ),
                Char('p') => Input(Field::Policy, Default::default()),
                Char('e') => Input(Field::Export, Default::default()),
                Char('r') => Input(Field::Restore, Default::default()),
                Char('n') => return self.inspect_ops(Inspect::Node, String::new()),
                Char('s') => return self.inspect_ops(Inspect::Storage, String::new()),
                _ => Menu,
            },
            Names(names, mut index) => {
                match key.code {
                    Esc => return,
                    Down | Char('j') => index = (index + 1).min(names.len() - 1),
                    Up | Char('k') => index = index.saturating_sub(1),
                    Enter => return self.select_identity(&names[index]),
                    _ => (),
                }
                Names(names, index)
            }
            Input(field, mut input) => {
                match key.code {
                    Esc => return,
                    Enter => match field {
                        Field::Identity => {
                            let name = input.value();
                            if !name.is_empty()
                                && let Err(e) = operations::validate_identity(name)
                            {
                                self.notice = e.to_string();
                            } else {
                                return self.select_identity(name);
                            }
                        }
                        Field::Policy => {
                            return self.inspect_ops(Inspect::Policy, input.value().into());
                        }
                        Field::Export | Field::Restore => {
                            if !Path::new(input.value()).is_absolute() {
                                self.notice = "Use an absolute file path".into();
                            } else if field == Field::Restore {
                                return self.prepare_ops(Some(input.value().into()));
                            } else {
                                return self.review_backup(input, None);
                            }
                        }
                    },
                    _ => {
                        input.handle_event(&Event::Key(key));
                    }
                }
                Input(field, input)
            }
            Waiting => {
                if key.code == Esc {
                    return;
                } else {
                    Waiting
                }
            }
            Review {
                field,
                input,
                snapshot,
                text,
                mut scroll,
            } => {
                match key.code {
                    Esc | Char('n') => {
                        self.mode = Mode::Operations(Input(field, input));
                        return;
                    }
                    Char('y') => {
                        let (binary, node, identity) = self.cli_context();
                        let title = if snapshot.is_some() {
                            "Restore"
                        } else {
                            "Export"
                        };
                        self.execute(
                            format!("{title} · {}", self.state().cli_identity()),
                            async move {
                                if let Some(restore) = snapshot {
                                    backup::restore(&binary, &node, identity.as_deref(), restore)
                                        .await
                                } else {
                                    backup::export(
                                        &binary,
                                        &node,
                                        identity.as_deref(),
                                        Path::new(input.value()),
                                    )
                                    .await
                                }
                            },
                        );
                        return;
                    }
                    Char('j') | Down => scroll = scroll.saturating_add(1),
                    Char('k') | Up => scroll = scroll.saturating_sub(1),
                    Home => scroll = 0,
                    _ => (),
                }
                Review {
                    field,
                    input,
                    snapshot,
                    text,
                    scroll,
                }
            }
        };
        self.mode = Mode::Operations(next);
    }

    fn select_identity(&mut self, name: &str) {
        self.current().identity = (!name.is_empty()).then(|| name.to_owned());
        self.notice = format!(
            "{} · {} · existing transactions keep their caller",
            self.node().name,
            self.state().cli_identity()
        );
    }

    fn cli_context(&self) -> (String, Node, Option<String>) {
        (
            self.workspace.config.binary.clone(),
            self.node().clone(),
            self.state().identity.clone(),
        )
    }

    fn inspect_ops(&mut self, kind: Inspect, subject: String) {
        let (binary, node, identity) = self.cli_context();
        let title = match kind {
            Inspect::Node => "Node ACP",
            Inspect::Storage => "Storage",
            Inspect::Policy => "Policy bindings",
        };
        self.execute(
            format!("{title} · {}", self.state().cli_identity()),
            async move {
                operations::inspect(&binary, &node, identity.as_deref(), kind, &subject).await
            },
        );
    }

    fn prepare_ops(&mut self, path: Option<String>) {
        let (binary, node, _) = self.cli_context();
        let (tx, id) = (self.tx.clone(), self.state().id);
        self.resolution += 1;
        let token = self.resolution;
        self.mode = Mode::Operations(Dialog::Waiting);
        tokio::spawn(async move {
            let result = match path.as_ref() {
                Some(path) => backup::prepare(&binary, Path::new(path))
                    .await
                    .map(Prepared::Restore),
                None => operations::identities(&binary, &node)
                    .await
                    .map(Prepared::Names),
            };
            let _ = tx
                .send(Message(id, Update::Prepared(token, path, result)))
                .await;
        });
    }

    pub(super) fn prepared(&mut self, token: u64, path: Option<String>, result: Result<Prepared>) {
        if self.resolution != token || !matches!(self.mode, Mode::Operations(Dialog::Waiting)) {
            return;
        }
        self.mode = Mode::Browse;
        match result {
            Ok(Prepared::Names(names)) if names.is_empty() => {
                self.notice = format!(
                    "No keyring candidates · use {} i for manual entry",
                    self.workspace.config.bindings.key('I')
                )
            }
            Ok(Prepared::Names(names)) => self.mode = Mode::Operations(Dialog::Names(names, 0)),
            Ok(Prepared::Restore(snapshot)) => {
                self.review_backup(path.unwrap().into(), Some(snapshot))
            }
            Err(e) => {
                self.current()
                    .show("Operations · failed".into(), format!("{e:#}"));
                self.panel = Panel::Detail;
            }
        }
    }

    fn review_backup(&mut self, input: Input, snapshot: Option<backup::Restore>) {
        let node = self.node();
        let (field, action) = if let Some(restore) = &snapshot {
            (
                Field::Restore,
                format!("Restore to a fresh node only.\n{}", restore.summary),
            )
        } else {
            (
                Field::Export,
                format!(
                    "Export a private backup (not encrypted):\n{}\nLegacy JSON: visible documents. CAR: also definitions, history, policies and relationships. No key export requested.",
                    input.value()
                ),
            )
        };
        let transport = if snapshot.is_some() && self.state().identity.is_none() {
            "Unsigned HTTP · one POST"
        } else {
            "CLI --development · server configuration unchanged"
        };
        let text = format!(
            "{} · {}\nIdentity: {}\n{transport}\n\n{action}",
            node.name,
            node.url,
            self.state().cli_identity()
        );
        self.mode = Mode::Operations(Dialog::Review {
            field,
            input,
            snapshot,
            text,
            scroll: 0,
        });
    }
}
