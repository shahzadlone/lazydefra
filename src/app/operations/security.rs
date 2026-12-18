use super::{App, Dialog, Mode, Node, Result};
use crate::{
    app::input::scroll_report,
    editor::Editor,
    process::{
        encryption,
        policy::{Change, Kind},
        signed::Matrix,
    },
};
use anyhow::{Context, ensure};
use crossterm::event::{KeyCode::*, KeyEvent};

#[derive(Clone, Copy)]
pub enum Action {
    Matrix,
    Encryption,
    Change(Kind),
}

impl Action {
    pub fn title(self) -> &'static str {
        match self {
            Self::Matrix => "Permission matrix · signed reads",
            Self::Encryption => "Encryption inspector",
            Self::Change(Kind::Policy) => "Add document policy",
            Self::Change(Kind::Grant) => "Grant document relationship",
            Self::Change(Kind::Revoke) => "Revoke document relationship",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Matrix => {
                " First line: alice,bob  (2–4 aliases)\n Next: Collection [DOC_ID]  (1–6 lines)"
            }
            Self::Encryption => {
                " Collection name, e.g. Book\n Reads encrypted indexes and samples document visibility."
            }
            Self::Change(Kind::Policy) => {
                " Paste document policy JSON · no secrets\n Adds a policy, never replaces one or binds a collection."
            }
            Self::Change(_) => {
                " Collection DOC_ID relation public_actor_DID\n Use the recipient's public DID, not a key or alias."
            }
        }
    }
}

pub struct Form {
    pub action: Action,
    pub editor: Editor,
    pub review: Option<Review>,
}

pub struct Review {
    pub text: String,
    pub scroll: (usize, u16),
    node: Node,
    plan: Plan,
}

enum Plan {
    Compare(Matrix),
    Inspect(String, String),
    Apply(Change, String),
}

impl App {
    pub(super) fn open_security(&mut self, key: char) {
        let action = match key {
            'm' => Action::Matrix,
            'x' => Action::Encryption,
            'a' => Action::Change(Kind::Policy),
            '+' => Action::Change(Kind::Grant),
            '-' => Action::Change(Kind::Revoke),
            _ => unreachable!(),
        };
        if !matches!(action, Action::Matrix) && self.state().identity.is_none() {
            self.notice = "Select a CLI alias first · l list or i enter".into();
            self.mode = Mode::Operations(Dialog::Menu);
            return;
        }
        self.mode = Mode::Operations(Dialog::Security(Box::new(Form {
            action,
            editor: Editor::default(),
            review: None,
        })));
    }

    fn review_security(&self, form: &Form) -> Result<Review> {
        let node = self.node();
        ensure!(!node.readonly, "Read-only profile · CLI disabled");
        let input = form.editor.text();
        let alias = || {
            self.state()
                .identity
                .clone()
                .context("Select a CLI alias first")
        };
        let (plan, details) = match form.action {
            Action::Matrix => {
                let matrix = Matrix::parse(&input)?;
                let details = matrix.preview();
                (Plan::Compare(matrix), details)
            }
            Action::Encryption => {
                let actor = alias()?;
                let collection = encryption::collection(&input)?;
                let details = format!(
                    "Signed CLI · {actor}\nCollection: {collection}\nList encrypted indexes and sample one _docID.\nNo key material requested."
                );
                (Plan::Inspect(collection.into(), actor), details)
            }
            Action::Change(kind) => {
                let actor = alias()?;
                let change = Change::parse(kind, &input)?;
                let details = format!(
                    "Signed CLI · {actor}\nWrite · check access afterwards; CLI may retry.\n\n{}",
                    change.preview()
                );
                (Plan::Apply(change, actor), details)
            }
        };
        let text = format!("Node: {}\nEndpoint: {}\n{details}", node.name, node.url);
        Ok(Review {
            text,
            scroll: (0, 0),
            node: node.clone(),
            plan,
        })
    }

    pub(super) fn security_key(&mut self, mut form: Box<Form>, key: KeyEvent) {
        if let Some(mut review) = form.review.take() {
            match key.code {
                Esc | Char('n') => (),
                Char('y') => {
                    let binary = self.workspace.config.binary.clone();
                    let node = review.node;
                    self.execute(form.action.title().into(), async move {
                        match review.plan {
                            Plan::Compare(matrix) => matrix.run(&binary, &node).await,
                            Plan::Inspect(collection, alias) => {
                                encryption::inspect(&binary, &node, &alias, &collection).await
                            }
                            Plan::Apply(change, alias) => {
                                change.apply(&binary, &node, &alias).await
                            }
                        }
                    });
                    return;
                }
                key => {
                    scroll_report(key, &mut review.scroll);
                    form.review = Some(review);
                }
            }
        } else {
            match key.code {
                Esc => {
                    self.mode = Mode::Operations(Dialog::Menu);
                    return;
                }
                F(5) => match self.review_security(&form) {
                    Ok(review) => form.review = Some(review),
                    Err(e) => self.notice = e.to_string(),
                },
                _ => {
                    if let Err(e) = form.editor.key(key) {
                        self.notice = e.to_string();
                    }
                }
            }
        }
        self.mode = Mode::Operations(Dialog::Security(form));
    }
}
