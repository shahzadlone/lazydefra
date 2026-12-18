use super::{input::scroll_report, *};
use crate::api::transfer::{self, Kind, Request, Review};
use crossterm::event::{Event, KeyCode::*, KeyEvent};
use tui_input::backend::crossterm::EventHandler;

pub enum Dialog {
    Menu,
    Edit(Form),
    Waiting(Form, u64, JoinHandle<()>),
    Review(Form, Result<Box<Review>, String>, (usize, u16)),
}

pub struct Form {
    pub kind: Kind,
    pub inputs: Vec<(&'static str, Input)>,
    pub index: usize,
    pub selection: Option<(String, Vec<String>)>,
}

impl Form {
    pub(super) fn active(&mut self) -> &mut Input {
        &mut self.inputs[self.index].1
    }

    fn new(app: &App, kind: Kind) -> Result<Self> {
        let state = app.state();
        if kind.writes_node() {
            anyhow::ensure!(!app.node().readonly, "Read-only profile · import disabled");
            anyhow::ensure!(
                !state.query.signed,
                "Unsigned import only · turn off signing in GraphQL"
            );
            anyhow::ensure!(
                state.advanced.transaction.is_none(),
                "Finish the transaction first · F12"
            );
        }
        let explorer = state
            .explorer
            .as_ref()
            .filter(|ex| app.panel == Panel::Detail && !matches!(ex.view, View::Report));
        let mut inputs = vec![(
            if kind.writes_node() {
                "Absolute input path"
            } else {
                "New absolute output path"
            },
            Input::default(),
        )];
        let mut selection = None;
        match kind {
            Kind::Backup => {
                let ex = explorer
                    .filter(|ex| ex.id().is_some())
                    .context("Open rows with v and select documents first")?;
                selection = Some((ex.collection.clone(), ex.selection()));
            }
            Kind::Restore => (),
            _ => {
                let name = explorer
                    .map(|ex| ex.collection.as_str())
                    .or_else(|| {
                        state
                            .collections
                            .items
                            .get(state.collections.index)
                            .map(|item| item.name.as_str())
                    })
                    .unwrap_or_default();
                inputs.push(("Collection", name.into()));
                match kind {
                    Kind::Import => {
                        inputs.push((r#"Optional mapping · {"source":"field"}"#, Input::default()))
                    }
                    Kind::Generate => {
                        inputs.push(("Count (1–10000) and seed (u32)", "10 42".into()))
                    }
                    _ => (),
                }
            }
        }
        Ok(Self {
            kind,
            inputs,
            index: 0,
            selection,
        })
    }

    fn request(&self) -> Request {
        let input = |i: usize| {
            self.inputs
                .get(i)
                .map(|(_, input)| input.value())
                .unwrap_or_default()
        };
        let (collection, ids) = self
            .selection
            .clone()
            .unwrap_or_else(|| (input(1).trim().into(), Vec::new()));
        Request {
            kind: self.kind,
            path: input(0).into(),
            collection,
            ids,
            options: input(2).into(),
        }
    }
}

impl App {
    fn wait_transfer(
        &mut self,
        form: Form,
        job: impl Future<Output = Result<Box<Review>>> + Send + 'static,
    ) -> Dialog {
        self.resolution += 1;
        let (id, token, tx) = (self.state().id, self.resolution, self.tx.clone());
        let task = tokio::spawn(async move {
            let result = job.await;
            let _ = tx.send(Message(id, Update::Transfer(token, result))).await;
        });
        Dialog::Waiting(form, token, task)
    }

    pub(super) fn transfer_received(
        &mut self,
        index: usize,
        token: u64,
        result: Result<Box<Review>>,
    ) {
        if index != self.selected
            || !matches!(&self.mode, Mode::Transfer(dialog) if matches!(dialog.as_ref(),Dialog::Waiting(_,current,_) if *current==token))
        {
            return;
        }
        let Mode::Transfer(dialog) = std::mem::replace(&mut self.mode, Mode::Browse) else {
            unreachable!()
        };
        let Dialog::Waiting(form, _, _) = *dialog else {
            unreachable!()
        };
        self.mode = Mode::Transfer(Box::new(Dialog::Review(
            form,
            result.map_err(|e| format!("Nothing submitted\n{e:#}")),
            (0, 0),
        )));
    }

    pub(super) fn transfer_key(&mut self, dialog: Dialog, key: KeyEvent) {
        let next = match dialog {
            Dialog::Menu => {
                let kind = match key.code {
                    Char('e') => Kind::Export,
                    Char('i') => Kind::Import,
                    Char('g') => Kind::Generate,
                    Char('b') => Kind::Backup,
                    Char('r') => Kind::Restore,
                    Esc => return,
                    _ => {
                        self.mode = Mode::Transfer(Box::new(Dialog::Menu));
                        return;
                    }
                };
                match Form::new(self, kind) {
                    Ok(form) => Dialog::Edit(form),
                    Err(e) => {
                        self.notice = e.to_string();
                        Dialog::Menu
                    }
                }
            }
            Dialog::Edit(mut form) => match key.code {
                Esc => Dialog::Menu,
                Enter => {
                    let (client, node, request) =
                        (self.client.clone(), self.node().clone(), form.request());
                    self.wait_transfer(form, async move {
                        transfer::prepare(&client, &node, request)
                            .await
                            .map(Box::new)
                    })
                }
                _ => {
                    let len = form.inputs.len();
                    match key.code {
                        Tab | Down => form.index = (form.index + 1) % len,
                        BackTab | Up => form.index = (form.index + len - 1) % len,
                        _ => {
                            form.active().handle_event(&Event::Key(key));
                        }
                    }
                    Dialog::Edit(form)
                }
            },
            Dialog::Waiting(form, _, task) if key.code == Esc => {
                task.abort();
                Dialog::Edit(form)
            }
            waiting @ Dialog::Waiting(..) => waiting,
            Dialog::Review(form, result, mut scroll) => match (key.code, result) {
                (Esc | Char('n'), _) => Dialog::Edit(form),
                (Char('y'), Ok(review)) => {
                    let (client, node) = (self.client.clone(), self.node().clone());
                    self.execute(form.kind.label().into(), async move {
                        review.apply(&client, &node).await
                    });
                    return;
                }
                (Char(c @ ('[' | ']')), Ok(mut review)) if form.kind.writes_node() => self
                    .wait_transfer(form, async move {
                        review.turn(if c == '[' { -1 } else { 1 }).await?;
                        Ok(review)
                    }),
                (_, result) => {
                    scroll_report(key.code, &mut scroll);
                    Dialog::Review(form, result, scroll)
                }
            },
        };
        self.mode = Mode::Transfer(Box::new(next));
    }
}
