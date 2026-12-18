use super::{input::scroll_report, *};
use crate::{
    api::{
        documents::{self, Action, Review},
        record::{self, Field, Record, Selection},
        relations::{self, Link},
    },
    editor::Editor,
};
use anyhow::ensure;
use crossterm::event::{KeyCode::*, KeyEvent};
use serde_json::{Map, Value};

pub struct Form {
    pub record: Record,
    pub action: Option<Action>,
    pub index: usize,
    pub values: Map<String, Value>,
}

impl Form {
    pub fn current(&self, name: &str) -> Option<&Value> {
        let first = self.record.rows.first()?.get(name)?;
        self.record
            .rows
            .iter()
            .skip(1)
            .all(|row| row.get(name) == Some(first))
            .then_some(first)
    }

    fn editor(&self, field: Option<&Field>) -> Result<Editor> {
        let mut editor = Editor::default();
        match field {
            None => editor.paste(&serde_json::to_string_pretty(&self.values)?)?,
            Some(field) => {
                ensure!(field.writable, "Read-only field");
                if let Some(value) = self
                    .values
                    .get(&field.name)
                    .or_else(|| self.current(&field.name))
                    && !value.is_null()
                {
                    if field.text() {
                        editor.paste(value.as_str().context("Expected text")?)?;
                    } else {
                        editor.paste(&value.to_string())?;
                    }
                }
            }
        }
        Ok(editor)
    }
}

fn parse(field: &Field, input: String) -> Result<Value> {
    let value = if field.text() {
        Value::String(input)
    } else {
        serde_json::from_str(&input).context("Expected a JSON value")?
    };
    ensure!(field.accepts(&value), "Expected {}", field.label());
    Ok(value)
}

pub enum Page {
    Menu,
    Fields(Form),
    Links(Vec<Link>, usize),
    Text(String, (usize, u16)),
    Review(Review, (usize, u16)),
}

pub struct Draft {
    pub editor: Editor,
    pub json: bool,
}

#[derive(Default)]
pub struct Dialog {
    // Only reads and preview preparation can be cancelled. Once submitted,
    // writes run in the node's foreground slot even if focus changes.
    // Keep the explorer (including its offset, marks and selection) untouched.
    pub pages: Vec<Page>,
    pub draft: Option<Draft>,
    waiting: Option<(u64, JoinHandle<()>)>,
}

impl Dialog {
    pub fn loading(&self) -> bool {
        self.waiting.is_some()
    }

    fn load(&mut self, app: &mut App, job: impl Future<Output = Result<Page>> + Send + 'static) {
        app.resolution += 1;
        let (token, id, tx) = (app.resolution, app.state().id, app.tx.clone());
        let task = tokio::spawn(async move {
            let result = job.await.map(Box::new);
            let _ = tx.send(Message(id, Update::Documents(token, result))).await;
        });
        self.waiting = Some((token, task));
    }

    fn links(&mut self, app: &mut App, collection: String, id: String) -> Result<()> {
        ensure!(
            self.pages.len() < 9,
            "Relation depth limit · Esc to go back"
        );
        let (client, node) = (app.client.clone(), app.node().clone());
        self.load(app, async move {
            let links = relations::links(&client, &node, &collection, &id).await?;
            ensure!(!links.is_empty(), "No visible related documents");
            Ok(Page::Links(links, 0))
        });
        Ok(())
    }

    fn open(
        &mut self,
        app: &mut App,
        collection: String,
        selection: Selection,
        action: Option<Action>,
    ) {
        let (client, node) = (app.client.clone(), app.node().clone());
        self.load(app, async move {
            let record = record::load(&client, &node, collection, selection, action).await?;
            if action == Some(Action::Delete) {
                let review = documents::prepare(
                    &client,
                    &node,
                    &record.collection,
                    Action::Delete,
                    record.rows,
                    Value::Object(Map::new()),
                )
                .await?;
                return Ok(Page::Review(review, (0, 0)));
            }
            Ok(Page::Fields(Form {
                record,
                action,
                index: 0,
                values: Map::new(),
            }))
        });
    }

    fn handle(&mut self, app: &mut App, key: KeyEvent) -> Result<bool> {
        if let Some((_, task)) = &self.waiting {
            if key.code == Esc {
                task.abort();
                self.waiting = None;
            }
            return Ok(true);
        }
        if key.code == Esc {
            if self.draft.take().is_none() {
                self.pages.pop();
            }
            return Ok(!self.pages.is_empty());
        }
        let ex = app.state().explorer.as_ref().unwrap();
        match self.pages.last_mut().unwrap() {
            Page::Menu => {
                let action = match key.code {
                    Char('a') => Some(Action::Create),
                    Char('u') => Some(Action::Update),
                    Char('d') => Some(Action::Delete),
                    Char('r') | Enter => None,
                    Char('l') => {
                        self.links(
                            app,
                            ex.collection.clone(),
                            ex.id().context("Select a row first")?.into(),
                        )?;
                        return Ok(true);
                    }
                    _ => return Ok(true),
                };
                ensure!(
                    action.is_none() || !app.node().readonly,
                    "Read-only profile · document writes disabled"
                );
                let selection = if action == Some(Action::Create) {
                    Selection::Page(Vec::new())
                } else if let View::Document(value) = &ex.view {
                    Selection::Open(value.clone())
                } else if action.is_some() && ex.marked.iter().any(|&marked| marked) {
                    Selection::Page(
                        ex.page
                            .rows
                            .iter()
                            .zip(ex.marked)
                            .filter(|(_, marked)| *marked)
                            .map(|(row, _)| row["_docID"].as_str().unwrap().to_owned())
                            .collect(),
                    )
                } else {
                    Selection::Page(vec![ex.id().context("Select a row first")?.into()])
                };
                self.open(app, ex.collection.clone(), selection, action);
            }
            Page::Links(links, index) => match key.code {
                Down | Char('j') => *index = (*index + 1).min(links.len() - 1),
                Up | Char('k') => *index = index.saturating_sub(1),
                Enter => {
                    let link = &links[*index];
                    let (name, id) = (link.collection.clone(), link.id.clone());
                    self.open(app, name, Selection::Page(vec![id]), None);
                }
                _ => (),
            },
            Page::Fields(form) => {
                let field = form.record.fields.get(form.index);
                if let Some(draft) = &mut self.draft {
                    match key.code {
                        F(5) if draft.json => {
                            let values: Map<String, Value> =
                                serde_json::from_str(&draft.editor.text())
                                    .context("Enter a JSON object")?;
                            for name in values.keys() {
                                ensure!(
                                    form.record
                                        .fields
                                        .iter()
                                        .any(|field| field.writable && field.name == *name),
                                    "Unknown or read-only field: {name:?}"
                                );
                            }
                            form.values = values;
                            self.draft = None;
                        }
                        Enter | F(5) if !draft.json => {
                            let field = field.unwrap();
                            let value = parse(field, draft.editor.text())?;
                            form.values.insert(field.name.clone(), value);
                            self.draft = None;
                        }
                        _ => draft.editor.key(key)?,
                    }
                    return Ok(true);
                }
                match key.code {
                    Down | Char('j') | Tab => {
                        form.index =
                            (form.index + 1).min(form.record.fields.len().saturating_sub(1))
                    }
                    Up | Char('k') | BackTab => form.index = form.index.saturating_sub(1),
                    Char('l') if form.action.is_none() => {
                        let name = form.record.collection.clone();
                        let id = form.record.rows[0]["_docID"].as_str().unwrap().to_owned();
                        self.links(app, name, id)?;
                    }
                    Enter if form.action.is_none() => {
                        let field = field.context("No stored fields")?;
                        let text = format!(
                            "{} · {}\n{}",
                            field.name,
                            field.label(),
                            serde_json::to_string_pretty(&form.record.rows[0][&field.name])?
                        );
                        self.pages.push(Page::Text(text, (0, 0)));
                    }
                    _ if form.action.is_none() => (),
                    F(2) | Enter => {
                        let json = key.code == F(2);
                        let field = if json {
                            None
                        } else {
                            Some(field.context("No editable fields")?)
                        };
                        self.draft = Some(Draft {
                            editor: form.editor(field)?,
                            json,
                        });
                    }
                    Backspace | Char('n') => {
                        let field = field.context("No field selected")?;
                        if key.code == Backspace {
                            form.values.remove(&field.name);
                        } else {
                            ensure!(field.accepts(&Value::Null), "Cannot set this field to null");
                            form.values.insert(field.name.clone(), Value::Null);
                        }
                    }
                    F(5) => {
                        let (client, node) = (app.client.clone(), app.node().clone());
                        let name = form.record.collection.clone();
                        let rows = form.record.rows.clone();
                        let action = form.action.unwrap();
                        let values = Value::Object(form.values.clone());
                        self.load(app, async move {
                            let review =
                                documents::prepare(&client, &node, &name, action, rows, values)
                                    .await?;
                            Ok(Page::Review(review, (0, 0)))
                        });
                    }
                    _ => (),
                }
            }
            Page::Text(_, scroll) => scroll_report(key.code, scroll),
            Page::Review(_, scroll) => match key.code {
                Char('n') => return Ok(false),
                Char('y') => {
                    let Page::Review(review, _) = self.pages.pop().unwrap() else {
                        unreachable!()
                    };
                    let (client, node) = (app.client.clone(), app.node().clone());
                    let title = format!("Document results · {}", ex.collection);
                    let ex = app.current().explorer.as_mut().unwrap();
                    ex.invalidate();
                    app.request(title, async move {
                        review.apply(&client, &node).await.map(Output::Text)
                    });
                    return Ok(false);
                }
                _ => scroll_report(key.code, scroll),
            },
        }
        Ok(true)
    }
}

impl App {
    pub(super) fn documents_received(&mut self, token: u64, result: Result<Box<Page>>) {
        if let Mode::Documents(dialog) = &mut self.mode
            && dialog
                .waiting
                .as_ref()
                .is_some_and(|(current, _)| *current == token)
        {
            dialog.waiting = None;
            dialog.pages.push(match result {
                Ok(page) => *page,
                Err(error) => Page::Text(format!("{error:#}"), (0, 0)),
            });
        }
    }

    pub(super) fn documents_key(&mut self, mut dialog: Box<Dialog>, key: KeyEvent) {
        match dialog.handle(self, key) {
            Ok(false) => return,
            Err(error) => self.notice = format!("{error:#}"),
            Ok(true) => (),
        }
        self.mode = Mode::Documents(dialog);
    }
}
