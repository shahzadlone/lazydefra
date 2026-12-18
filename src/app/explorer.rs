use crossterm::event::{Event, KeyCode::*, KeyEvent};
use serde_json::Value;
use tui_input::backend::crossterm::EventHandler;

use super::*;
use crate::api::{
    edit,
    explore::{self, PAGE_SIZE, Page},
};

pub enum Output {
    Text(String),
    Page(Explorer),
    Document(Value),
}

pub enum View {
    Rows,
    Document(Value),
    Report,
}

pub struct Explorer {
    pub collection: String,
    pub search: String,
    pub offset: usize,
    pub page: Page,
    pub selected: usize,
    pub marked: [bool; PAGE_SIZE],
    pub view: View,
    reload: bool,
}

impl Explorer {
    pub(super) fn invalidate(&mut self) {
        self.reload = true;
        self.marked.fill(false);
        self.view = View::Report;
    }

    pub fn id(&self) -> Option<&str> {
        self.page.rows.get(self.selected)?["_docID"].as_str()
    }

    pub(super) fn selection(&self) -> Vec<String> {
        if matches!(self.view, View::Rows) && self.marked.contains(&true) {
            self.page
                .rows
                .iter()
                .zip(self.marked)
                .filter(|(_, marked)| *marked)
                .map(|(row, _)| row["_docID"].as_str().unwrap().to_owned())
                .collect()
        } else {
            self.id().map(str::to_owned).into_iter().collect()
        }
    }

    fn title(&self) -> String {
        format!(
            "{} · Page {}{}",
            self.collection,
            self.offset / PAGE_SIZE + 1,
            if self.page.more {
                " · more →"
            } else {
                " · end"
            }
        )
    }
}

pub enum ExplorerMode {
    Search(Input),
    Patch(Input),
    Review {
        input: Input,
        patch: Value,
        preview: String,
        scroll: (u16, u16),
    },
}

impl State {
    pub(super) fn complete(&mut self, result: Result<Output>) {
        if let Some(explorer) = &mut self.explorer {
            explorer.view = View::Report;
        }
        match result {
            Err(error) => self.output = format!("{error:#}"),
            Ok(Output::Text(text)) => self.output = text,
            Ok(Output::Page(explorer)) => {
                self.title = explorer.title();
                self.output.clear();
                self.explorer = Some(explorer);
            }
            Ok(Output::Document(value)) => {
                self.output = serde_json::to_string_pretty(&value).expect("JSON document");
                if let Some(explorer) = &mut self.explorer {
                    explorer.view = View::Document(value);
                }
            }
        }
    }
}

impl App {
    pub(super) fn open_page(&mut self, collection: String, offset: usize, search: String) {
        let (client, node) = (self.client.clone(), self.node().clone());
        self.request(format!("Documents · {collection}"), async move {
            let page = explore::page(&client, &node, &collection, offset, &search).await?;
            Ok(Output::Page(Explorer {
                collection,
                search,
                offset,
                page,
                selected: 0,
                marked: [false; PAGE_SIZE],
                view: View::Rows,
                reload: false,
            }))
        });
    }

    fn indexes(&mut self, name: String) {
        let (client, node) = (self.client.clone(), self.node().clone());
        self.request(format!("Indexes · {name}"), async move {
            explore::indexes(&client, &node, &name)
                .await
                .map(Output::Text)
        });
    }

    // Consume only keys owned by the explorer. Normal node switching and
    // scrolling keep working while a request is in flight on another node.
    pub(super) fn explorer_key(&mut self, key: crossterm::event::KeyCode) -> bool {
        let state = self.state();
        if state.busy {
            return false;
        }
        if self.panel == Panel::Collections && key == Char('i') {
            if let Some(item) = state.collections.items.get(state.collections.index) {
                let name = item.name.clone();
                self.current().explorer = None;
                self.indexes(name);
            }
            return true;
        }
        if self.panel != Panel::Detail {
            return false;
        }
        let Some(ex) = &state.explorer else {
            return false;
        };
        let rows = matches!(ex.view, View::Rows);
        match key {
            Esc if rows => self.panel = Panel::Collections,
            Char(' ') if rows && ex.id().is_some() => {
                let ex = self.current().explorer.as_mut().unwrap();
                ex.marked[ex.selected] ^= true;
            }
            F(6) if !matches!(ex.view, View::Report) => {
                if let Some(id) = ex.id() {
                    self.open_history(ex.collection.clone(), id.to_owned());
                } else {
                    self.notice = "Select a document first".into();
                }
            }
            F(4) if !matches!(ex.view, View::Report) => {
                let mut dialog = documents::Dialog::default();
                dialog.pages.push(documents::Page::Menu);
                self.mode = Mode::Documents(Box::new(dialog));
            }
            Esc if ex.reload => {
                let (collection, offset, search) =
                    (ex.collection.clone(), ex.offset, ex.search.clone());
                self.current().explorer = None;
                self.open_page(collection, offset, search);
            }
            Esc => {
                let title = ex.title();
                let state = self.current();
                state.title = title;
                state.output.clear();
                state.scroll = (0, 0);
                state.explorer.as_mut().unwrap().view = View::Rows;
            }
            Char('r') => self.open_page(ex.collection.clone(), ex.offset, ex.search.clone()),
            Char('/') => {
                self.mode = Mode::Explorer(ExplorerMode::Search(ex.search.as_str().into()))
            }
            Char('i') => self.indexes(ex.collection.clone()),
            Down | Char('j') | Up | Char('k') if rows => {
                let delta = if matches!(key, Down | Char('j')) {
                    1
                } else {
                    -1
                };
                let index = ex
                    .selected
                    .saturating_add_signed(delta)
                    .min(ex.page.rows.len().saturating_sub(1));
                self.current().explorer.as_mut().unwrap().selected = index;
            }
            PageDown | Char('n') | PageUp | Char('p') if rows => {
                let next = matches!(key, PageDown | Char('n'));
                if (next && !ex.page.more) || (!next && ex.offset == 0) {
                    self.notice = if next { "Last page" } else { "First page" }.into();
                    return true;
                }
                let offset = if next {
                    ex.offset + PAGE_SIZE
                } else {
                    ex.offset - PAGE_SIZE
                };
                self.open_page(ex.collection.clone(), offset, ex.search.clone());
            }
            Enter | Char('c') if rows || matches!(ex.view, View::Document(_)) => {
                let Some(id) = ex.id() else {
                    return true;
                };
                let (name, id) = (ex.collection.clone(), id.to_owned());
                let (client, node) = (self.client.clone(), self.node().clone());
                if key == Char('c') {
                    self.request(format!("Commits · {name} · {id}"), async move {
                        explore::history(&client, &node, &name, &id)
                            .await
                            .map(Output::Text)
                    });
                } else {
                    self.request(format!("Document · {name}"), async move {
                        edit::document(&client, &node, &name, &id)
                            .await
                            .map(Output::Document)
                    });
                }
            }
            Char('m') => self.open_lab_form(lab::Task::Compare),
            Char('e') => {
                if self.node().readonly {
                    self.notice = "Read-only profile · editing disabled".into();
                } else if matches!(ex.view, View::Document(_)) {
                    self.mode = Mode::Explorer(ExplorerMode::Patch(Input::default()));
                } else {
                    self.notice = "Open a document with Enter before editing".into();
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn explorer_input(&mut self, mut mode: ExplorerMode, key: KeyEvent) {
        let Some(ex) = &self.state().explorer else {
            return;
        };
        match &mut mode {
            ExplorerMode::Search(input) => match key.code {
                Esc => return,
                Enter => {
                    self.open_page(ex.collection.clone(), 0, input.value().trim().into());
                    return;
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                }
            },
            ExplorerMode::Patch(input) => match key.code {
                Esc => return,
                Enter => {
                    let View::Document(before) = &ex.view else {
                        return;
                    };
                    let review = serde_json::from_str(input.value())
                        .context("Invalid JSON object")
                        .and_then(|patch| Ok((edit::preview(before, &patch)?, patch)));
                    match review {
                        Ok((changes, patch)) => {
                            let preview = format!(
                                "{} · {}\n{} / {}\n\n{}",
                                self.node().name,
                                self.node().url,
                                ex.collection,
                                ex.id().unwrap(),
                                changes
                            );
                            mode = ExplorerMode::Review {
                                input: std::mem::take(input),
                                patch,
                                preview,
                                scroll: (0, 0),
                            };
                        }
                        Err(error) => self.notice = format!("{error:#}"),
                    }
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                }
            },
            ExplorerMode::Review {
                input,
                patch,
                preview,
                scroll,
            } => match key.code {
                Char('n') => return,
                Esc => mode = ExplorerMode::Patch(std::mem::take(input)),
                Char('y') => {
                    self.apply_patch(patch.take());
                    return;
                }
                Char('j') | Down => {
                    scroll.0 = scroll
                        .0
                        .saturating_add(1)
                        .min(preview.lines().count().saturating_sub(1) as u16)
                }
                Char('k') | Up => scroll.0 = scroll.0.saturating_sub(1),
                Char('l') | Right => scroll.1 = scroll.1.saturating_add(8),
                Char('h') | Left => scroll.1 = scroll.1.saturating_sub(8),
                Home => *scroll = (0, 0),
                _ => (),
            },
        }
        self.mode = Mode::Explorer(mode);
    }

    fn apply_patch(&mut self, patch: Value) {
        let (client, node) = (self.client.clone(), self.node().clone());
        let ex = self.current().explorer.as_mut().unwrap();
        let (name, id) = (ex.collection.clone(), ex.id().unwrap().to_owned());
        let View::Document(before) = std::mem::replace(&mut ex.view, View::Report) else {
            return;
        };
        ex.invalidate();
        self.request(format!("Patch · {name} · {id}"), async move {
            let changes = edit::apply(&client, &node, &name, &id, &before, &patch).await?;
            Ok(Output::Text(format!(
                "Committed · verified by readback\n\n{changes}"
            )))
        });
    }
}
