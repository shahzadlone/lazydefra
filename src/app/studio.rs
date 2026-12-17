use super::{input::scroll_report, *};
use crate::{
    api::studio::{self, Kind, Review},
    editor::Editor,
};
use crossterm::event::{KeyCode::*, KeyEvent};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Drafts(BTreeMap<Kind, Editor>);

impl Drafts {
    pub fn get(&self, kind: Kind) -> Option<&Editor> {
        self.0.get(&kind)
    }
    pub(super) fn edit(&mut self, kind: Kind) -> &mut Editor {
        self.0.entry(kind).or_default()
    }
}

pub enum Dialog {
    Menu,
    Compare(usize),
    Edit(Kind),
    Waiting(Kind, u64, JoinHandle<()>),
    Review(Kind, Box<Review>, (usize, u16)),
}

impl App {
    fn preview_schema(&mut self, kind: Kind) {
        let input = self
            .state()
            .drafts
            .get(kind)
            .map(Editor::text)
            .unwrap_or_default();
        self.resolution += 1;
        let (id, token, tx, client, node) = (
            self.state().id,
            self.resolution,
            self.tx.clone(),
            self.client.clone(),
            self.node().clone(),
        );
        let task = tokio::spawn(async move {
            let result = studio::prepare(&client, &node, kind, input)
                .await
                .map(Box::new);
            let _ = tx.send(Message(id, Update::Studio(token, result))).await;
        });
        self.mode = Mode::Studio(Dialog::Waiting(kind, token, task));
    }

    pub(super) fn studio_received(&mut self, token: u64, result: Result<Box<Review>>) {
        if let Mode::Studio(Dialog::Waiting(kind, current, _)) = self.mode
            && token == current
        {
            let review = result.unwrap_or_else(|error| {
                Box::new(Review {
                    text: format!("Cannot prepare change\n{error:#}"),
                    plan: None,
                })
            });
            self.mode = Mode::Studio(Dialog::Review(kind, review, (0, 0)));
        }
    }

    pub(super) fn studio_key(&mut self, dialog: Dialog, key: KeyEvent) {
        use Dialog::*;
        let next = match dialog {
            Menu => match key.code {
                Esc => return,
                Char('g') => {
                    let (client, node) = (self.client.clone(), self.node().clone());
                    return self.execute("Relationships".into(), async move {
                        studio::relationships(&client, &node).await
                    });
                }
                Char('c') if self.states.len() > 1 => {
                    Compare((self.selected + 1) % self.states.len())
                }
                Char('c') => {
                    self.notice = "Add another profile to compare".into();
                    Menu
                }
                Char('l') => Edit(Kind::Lens),
                Char('a' | 'm' | 'i' | 'd') if self.node().readonly => {
                    self.notice = "Read-only profile · schema changes disabled".into();
                    Menu
                }
                Char('a') => Edit(Kind::Add),
                Char('m') => Edit(Kind::Patch),
                Char('i') => Edit(Kind::Index),
                Char('d') => Edit(Kind::Drop),
                _ => Menu,
            },
            Compare(mut index) => {
                let len = self.states.len();
                match key.code {
                    Esc => {
                        self.mode = Mode::Studio(Menu);
                        return;
                    }
                    Char('j') | Down | Tab | Char('k') | Up | BackTab => {
                        let step = if matches!(key.code, Char('k') | Up | BackTab) {
                            len - 1
                        } else {
                            1
                        };
                        index = (index + step) % len;
                        if index == self.selected {
                            index = (index + step) % len;
                        }
                    }
                    Enter => {
                        let (client, left, right) = (
                            self.client.clone(),
                            self.node().clone(),
                            self.workspace.config.nodes[index].clone(),
                        );
                        return self.execute("Schema comparison".into(), async move {
                            studio::compare(&client, &left, &right).await
                        });
                    }
                    _ => (),
                }
                Compare(index)
            }
            Edit(kind) => match key.code {
                Esc => Menu,
                F(5) => return self.preview_schema(kind),
                _ => {
                    if let Err(e) = self.current().drafts.edit(kind).key(key) {
                        self.notice = e.to_string()
                    }
                    Edit(kind)
                }
            },
            Waiting(kind, token, task) => {
                if key.code == Esc {
                    task.abort();
                    Edit(kind)
                } else {
                    Waiting(kind, token, task)
                }
            }
            Review(kind, mut review, mut scroll) => match key.code {
                Esc | Char('n') => Edit(kind),
                Char('y') if review.plan.is_some() => {
                    let plan = review.plan.take().unwrap();
                    let (client, node) = (self.client.clone(), self.node().clone());
                    return self.execute("Schema change".into(), async move {
                        plan.apply(&client, &node).await
                    });
                }
                _ => {
                    scroll_report(key.code, &mut scroll);
                    Review(kind, review, scroll)
                }
            },
        };
        self.mode = Mode::Studio(next);
    }
}
