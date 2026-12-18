use super::{input::scroll_report, *};
use crate::api::{
    documents::Review,
    history::{self, History},
};
use crossterm::event::KeyCode::{self, *};
use std::sync::Arc;

pub struct Browser {
    pub history: Arc<History>,
    pub selected: usize,
    pub pinned: Option<usize>,
    pub pan: u16,
}

pub enum Page {
    Graph(Browser),
    Fields(Vec<String>, usize),
    Report(String, (usize, u16)),
    Review(Box<Review>, (usize, u16)),
}

#[derive(Default)]
pub struct Dialog {
    pub pages: Vec<Page>,
    waiting: Option<(u64, JoinHandle<()>)>,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        if let Some((_, task)) = self.waiting.take() {
            task.abort();
        }
    }
}

impl Dialog {
    pub fn loading(&self) -> bool {
        self.waiting.is_some()
    }

    fn read(&mut self, app: &mut App, job: impl Future<Output = Result<Page>> + Send + 'static) {
        app.resolution += 1;
        let (token, id, tx) = (app.resolution, app.state().id, app.tx.clone());
        let task = tokio::spawn(async move {
            let result = job.await.map(Box::new);
            let _ = tx.send(Message(id, Update::History(token, result))).await;
        });
        self.waiting = Some((token, task));
    }

    fn browser(&self) -> &Browser {
        let Page::Graph(browser) = &self.pages[0] else {
            unreachable!()
        };
        browser
    }

    fn handle(&mut self, app: &mut App, key: KeyCode) -> Result<bool> {
        if self.loading() {
            if key == Esc {
                self.waiting.take().unwrap().1.abort();
                return Ok(!self.pages.is_empty());
            }
            return Ok(true);
        }
        if key == Esc {
            self.pages.pop();
            return Ok(!self.pages.is_empty());
        }
        match self.pages.last_mut().unwrap() {
            Page::Graph(browser) => {
                let index = browser.selected;
                let last = browser.history.commits.len() - 1;
                match key {
                    Char('j') | Down => browser.selected = (index + 1).min(last),
                    Char('k') | Up => browser.selected = index.saturating_sub(1),
                    PageDown => browser.selected = (index + 10).min(last),
                    PageUp => browser.selected = index.saturating_sub(10),
                    Home => {
                        browser.selected = 0;
                        browser.pan = 0;
                    }
                    End => browser.selected = last,
                    Char('h') | Left => browser.pan = browser.pan.saturating_sub(8),
                    Char('l') | Right => browser.pan = browser.pan.saturating_add(8),
                    Char(' ') => browser.pinned = (browser.pinned != Some(index)).then_some(index),
                    Char('r') => {
                        anyhow::ensure!(
                            !app.node().readonly,
                            "Read-only profile · restore disabled"
                        );
                        let fields = browser.history.candidates(index)?;
                        self.pages.push(Page::Fields(fields, 0));
                    }
                    Enter | Char('d' | 'p') => {
                        let history = browser.history.clone();
                        let pinned = browser.pinned;
                        let (client, node) = (app.client.clone(), app.node().clone());
                        self.read(app, async move {
                            let text = match key {
                                Enter => history.inspect(&client, &node, index).await?,
                                Char('p') => history.evidence(&client, &node, index).await?,
                                _ => {
                                    history
                                        .compare(
                                            &client,
                                            &node,
                                            pinned.context("Pin a commit with Space first")?,
                                            index,
                                        )
                                        .await?
                                }
                            };
                            Ok(Page::Report(text, (0, 0)))
                        });
                    }
                    _ => (),
                }
            }
            Page::Fields(fields, index) => match key {
                Char('j') | Down => *index = (*index + 1).min(fields.len() - 1),
                Char('k') | Up => *index = index.saturating_sub(1),
                Enter => {
                    let field = fields[*index].clone();
                    let browser = self.browser();
                    let (history, index) = (browser.history.clone(), browser.selected);
                    let (client, node) = (app.client.clone(), app.node().clone());
                    self.read(app, async move {
                        let review = history.restore(&client, &node, index, &field).await?;
                        Ok(Page::Review(Box::new(review), (0, 0)))
                    });
                }
                _ => (),
            },
            Page::Report(_, scroll) => scroll_report(key, scroll),
            Page::Review(_, scroll) => match key {
                Char('n') => self.pages.truncate(1),
                Char('y') => {
                    let Page::Review(plan, _) = self.pages.pop().unwrap() else {
                        unreachable!()
                    };
                    let history = self.browser().history.clone();
                    let (client, node) = (app.client.clone(), app.node().clone());
                    app.current().explorer.as_mut().unwrap().invalidate();
                    app.request(format!("Restore · {}", history.collection), async move {
                        history.apply(&client, &node, *plan).await.map(Output::Text)
                    });
                    return Ok(false);
                }
                _ => scroll_report(key, scroll),
            },
        }
        Ok(true)
    }
}

impl App {
    pub(super) fn open_history(&mut self, collection: String, id: String) {
        let mut dialog = Box::<Dialog>::default();
        let (client, node) = (self.client.clone(), self.node().clone());
        dialog.read(self, async move {
            let history = history::load(&client, &node, collection, id).await?;
            Ok(Page::Graph(Browser {
                history: Arc::new(history),
                selected: 0,
                pinned: None,
                pan: 0,
            }))
        });
        self.mode = Mode::History(dialog);
    }

    pub(super) fn history_received(&mut self, token: u64, result: Result<Box<Page>>) {
        if let Mode::History(dialog) = &mut self.mode
            && dialog
                .waiting
                .as_ref()
                .is_some_and(|(current, _)| *current == token)
        {
            dialog.waiting = None;
            dialog.pages.push(match result {
                Ok(page) => *page,
                Err(e) => Page::Report(format!("{e:#}"), (0, 0)),
            });
        }
    }

    pub(super) fn history_key(&mut self, mut dialog: Box<Dialog>, key: KeyCode) {
        match dialog.handle(self, key) {
            Ok(false) => return,
            Ok(true) => (),
            Err(e) => dialog.pages.push(Page::Report(format!("{e:#}"), (0, 0))),
        }
        self.mode = Mode::History(dialog);
    }
}
