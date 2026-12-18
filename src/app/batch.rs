use super::{input::scroll_report, *};
use crate::api::query::{self, Kind};
use anyhow::{bail, ensure};
use crossterm::event::{Event, KeyCode::*, KeyEvent};
use futures_util::{StreamExt, stream};
use serde_json::Value;
use std::{collections::HashSet, fmt::Write};
use tui_input::backend::crossterm::EventHandler;

const MAX_TARGETS: usize = 32;

pub struct Selection {
    pub marked: Vec<bool>,
    pub index: usize,
    pub group: usize,
}

pub enum Dialog {
    Select(Selection),
    Command(Selection, Input),
    Review {
        selection: Selection,
        plan: Plan,
        scroll: (usize, u16),
    },
    Results {
        index: usize,
        detail: bool,
        scroll: (usize, u16),
    },
}

enum Action {
    Collections,
    Command(String),
    Graphql(String, Value),
}

struct Job {
    id: usize,
    node: Node,
    args: Vec<String>,
}

pub struct Plan {
    action: Action,
    jobs: Vec<Job>,
    rows: Vec<Row>,
    pub text: String,
}

pub enum Outcome {
    Skipped(String),
    Pending,
    Done(String),
    Failed(String),
}
pub struct Row {
    id: usize,
    pub label: String,
    pub outcome: Outcome,
}
#[derive(Default)]
pub struct Batch {
    pub rows: Vec<Row>,
}

impl Batch {
    pub(super) fn complete(&mut self, id: usize, result: Result<String>) {
        let row = self
            .rows
            .iter_mut()
            .find(|r| r.id == id)
            .expect("pending batch member");
        row.outcome = match result {
            Ok(text) => Outcome::Done(text),
            Err(e) => Outcome::Failed(format!("{e:#}")),
        };
    }

    fn pending(&self) -> bool {
        self.rows
            .iter()
            .any(|r| matches!(r.outcome, Outcome::Pending))
    }
    pub fn reference(&self) -> Option<(usize, &str)> {
        self.rows
            .iter()
            .enumerate()
            .find_map(|(i, r)| match &r.outcome {
                Outcome::Done(text) => Some((i, text.as_str())),
                _ => None,
            })
    }
}

impl App {
    pub(super) fn open_batch(&mut self) {
        let mut marked = vec![false; self.states.len()];
        marked[self.selected] = true;
        self.mode = Mode::Batch(Dialog::Select(Selection {
            marked,
            index: self.selected,
            group: 0,
        }));
    }

    pub(super) fn batch_key(&mut self, dialog: Dialog, key: KeyEvent) {
        use Dialog::*;
        let next = match dialog {
            Select(mut s) => {
                let groups = &self.workspace.config.groups;
                match key.code {
                    Esc => return,
                    Down | Char('j') => s.index = (s.index + 1).min(s.marked.len() - 1),
                    Up | Char('k') => s.index = s.index.saturating_sub(1),
                    Char(' ') => {
                        s.marked[s.index] ^= true;
                        s.group = 0;
                    }
                    Char('a') => {
                        s.marked.fill(true);
                        s.group = 0;
                    }
                    Char('n') => {
                        s.marked.fill(false);
                        s.group = 0;
                    }
                    Tab if !groups.is_empty() => {
                        let (_, members) = groups.iter().nth(s.group % groups.len()).unwrap();
                        s.group = s.group % groups.len() + 1;
                        for (mark, node) in s.marked.iter_mut().zip(&self.workspace.config.nodes) {
                            *mark = members.contains(&node.name);
                        }
                    }
                    Char('b') if !self.batch.rows.is_empty() => {
                        self.show_results();
                        return;
                    }
                    Char(':') => {
                        self.mode = Mode::Batch(Command(s, Input::default()));
                        return;
                    }
                    Char('c') => return self.preview_batch(s, Action::Collections),
                    Char('g') => {
                        let draft = self.state().query.draft();
                        match draft.variables().and_then(|v| {
                            let (kind, query) = query::prepare(&draft.query, false)?;
                            ensure!(
                                kind != Kind::Subscribe,
                                "Subscriptions require a single node"
                            );
                            Ok(Action::Graphql(query, v))
                        }) {
                            Ok(action) => return self.preview_batch(s, action),
                            Err(e) => self.notice = format!("Check the current GraphQL draft: {e}"),
                        }
                    }
                    _ => (),
                }
                Select(s)
            }
            Command(s, mut input) => match key.code {
                Esc => Select(s),
                Enter => {
                    return self.preview_batch(s, Action::Command(input.value().trim().into()));
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                    Command(s, input)
                }
            },
            Review {
                selection,
                plan,
                mut scroll,
            } => match key.code {
                Esc | Char('n') => match plan.action {
                    Action::Command(text) => Command(selection, text.into()),
                    _ => Select(selection),
                },
                Char('y') => {
                    self.run_batch(plan);
                    return;
                }
                _ => {
                    scroll_report(key.code, &mut scroll);
                    Review {
                        selection,
                        plan,
                        scroll,
                    }
                }
            },
            Results {
                mut index,
                mut detail,
                mut scroll,
            } => {
                match key.code {
                    Esc if detail => {
                        detail = false;
                        scroll = (0, 0);
                    }
                    Esc => return,
                    Enter => detail = true,
                    _ if detail => scroll_report(key.code, &mut scroll),
                    Down | Char('j') => index = (index + 1).min(self.batch.rows.len() - 1),
                    Up | Char('k') => index = index.saturating_sub(1),
                    _ => (),
                }
                Results {
                    index,
                    detail,
                    scroll,
                }
            }
        };
        self.mode = Mode::Batch(next);
    }

    fn preview_batch(&mut self, selection: Selection, action: Action) {
        match self.plan(&selection, &action) {
            Ok((rows, jobs, text)) => {
                self.mode = Mode::Batch(Dialog::Review {
                    selection,
                    plan: Plan {
                        action,
                        rows,
                        jobs,
                        text,
                    },
                    scroll: (0, 0),
                })
            }
            Err(e) => {
                self.notice = e.to_string();
                self.mode = Mode::Batch(match action {
                    Action::Command(text) => Dialog::Command(selection, text.into()),
                    _ => Dialog::Select(selection),
                });
            }
        }
    }

    fn plan(&self, selection: &Selection, action: &Action) -> Result<(Vec<Row>, Vec<Job>, String)> {
        ensure!(!self.batch.pending(), "Batch still running · b results");
        if matches!(action, Action::Graphql(..)) {
            ensure!(
                !self.state().query.signed,
                "Signed drafts require single-node review in GraphQL"
            );
            ensure!(
                self.state().advanced.transaction.is_none(),
                "Finish the transaction before batching this draft"
            );
        }
        ensure!(
            selection.marked.iter().filter(|m| **m).count() <= MAX_TARGETS,
            "Choose at most {MAX_TARGETS} profiles"
        );
        let mut jobs = Vec::new();
        let mut rows = Vec::new();
        let mut text = String::new();
        let mut seen = HashSet::new();
        for ((state, node), selected) in self
            .states
            .iter()
            .zip(&self.workspace.config.nodes)
            .zip(&selection.marked)
        {
            if !selected {
                continue;
            }
            let actor = match action {
                Action::Command(_) => state.cli_identity(),
                _ => "unsigned HTTP",
            };
            let label = format!("{} · {} · {actor}", node.name, node.url);
            let endpoint = match node.url.strip_prefix("http://localhost") {
                Some(port) if port.is_empty() || port.starts_with(':') => {
                    std::borrow::Cow::Owned(format!("http://127.0.0.1{port}"))
                }
                _ => std::borrow::Cow::Borrowed(node.url.as_str()),
            };
            let reason = if state.busy {
                Some("busy")
            } else if node.readonly && !matches!(action, Action::Collections) {
                Some("read-only")
            } else if matches!(action, Action::Graphql(..)) && state.advanced.transaction.is_some()
            {
                Some("transaction")
            } else if matches!(action, Action::Graphql(..)) && state.query.signed {
                Some("signed mode")
            } else if !seen.insert(endpoint) {
                Some("duplicate endpoint")
            } else {
                None
            };
            let outcome = if let Some(reason) = reason {
                writeln!(text, "SKIP ({reason}) {label}")?;
                Outcome::Skipped(reason.into())
            } else {
                let args = if let Action::Command(input) = action {
                    process::command_args(node, state.identity.as_deref(), input)
                        .map_err(|e| anyhow::anyhow!("{}: {e:#}", node.name))?
                } else {
                    vec![]
                };
                writeln!(text, "RUN  {label}")?;
                if let Some(root) = &node.rootdir
                    && matches!(action, Action::Command(_))
                {
                    writeln!(text, "     root: {}", root.display())?;
                }
                jobs.push(Job {
                    id: state.id,
                    node: node.clone(),
                    args,
                });
                Outcome::Pending
            };
            rows.push(Row {
                id: state.id,
                label,
                outcome,
            });
        }
        ensure!(
            !jobs.is_empty(),
            "No eligible targets · check selection, busy or read-only profiles"
        );
        match action {
            Action::Collections => {
                text.push_str("\nList visible collection names (generated read).")
            }
            Action::Command(input) => {
                if shell_words::split(input)?
                    .iter()
                    .any(|s| s == "--identity-name" || s.starts_with("--identity-name="))
                {
                    bail!("Choose each profile's identity separately before batching");
                }
                write!(
                    text,
                    "\nCLI · may write · {}\n{input}",
                    self.workspace.config.binary
                )?;
            }
            Action::Graphql(query, vars) => write!(
                text,
                "\nGraphQL · may write\n{query}\n\nVariables\n{vars:#}"
            )?,
        }
        Ok((rows, jobs, text))
    }

    fn show_results(&mut self) {
        self.mode = Mode::Batch(Dialog::Results {
            index: 0,
            detail: false,
            scroll: (0, 0),
        });
    }

    fn run_batch(&mut self, plan: Plan) {
        let Plan {
            rows, jobs, action, ..
        } = plan;
        for state in &mut self.states {
            if jobs.iter().any(|job| job.id == state.id) {
                state.busy = true;
                state.log("Workspace action · queued".into());
            }
        }
        self.batch.rows = rows;
        self.show_results();
        let (tx, client, binary) = (
            self.tx.clone(),
            self.client.clone(),
            self.workspace.config.binary.clone(),
        );
        tokio::spawn(async move {
            let run = stream::iter(jobs).for_each_concurrent(4, |job| {
                let (tx, action, client, binary) = (&tx, &action, &client, &binary);
                async move {
                    let result = action.run(client, binary, &job).await;
                    let _ = tx.send(Message(job.id, Update::Batch(result))).await;
                }
            });
            tokio::select! { biased; _=tx.closed()=>(), _=run=>() }
        });
    }
}

impl Action {
    async fn run(&self, client: &reqwest::Client, binary: &str, job: &Job) -> Result<String> {
        match self {
            Self::Collections => {
                let names = api::collections(client, &job.node)
                    .await?
                    .into_iter()
                    .map(|item| item.name)
                    .collect::<Vec<_>>();
                Ok(serde_json::to_string_pretty(&names)?)
            }
            Self::Command(_) => {
                let mut text = process::checked(binary, &job.args).await?;
                text.retain(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'));
                Ok(text)
            }
            Self::Graphql(query, vars) => {
                let body = query::response(client, &job.node, query, vars).await?;
                if body
                    .get("errors")
                    .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
                {
                    bail!("GraphQL reported errors:\n{body:#}");
                }
                ensure!(body["data"].is_object(), "Missing GraphQL data");
                Ok(serde_json::to_string_pretty(&body)?)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviews_exact_eligible_targets_and_keeps_results_in_profile_order() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profiles.toml");
        std::fs::write(
            &path,
            r#"
[[nodes]]
name="one"
url="http://localhost:9181"
[[nodes]]
name="readonly"
url="http://localhost:9182"
readonly=true
[[nodes]]
name="alias"
url="http://127.0.0.1:9181"
[[nodes]]
name="busy"
url="http://localhost:9183"
[[nodes]]
name="two"
url="http://localhost:9184"
"#,
        )?;
        let (tx, _rx) = mpsc::channel(1);
        let mut app = App::new(Workspace::load(path, false)?, None, tx)?;
        app.states[0].identity = Some("alice".into());
        app.states[3].busy = true;
        let selection = Selection {
            marked: vec![true; 5],
            index: 0,
            group: 0,
        };
        let (rows, jobs, text) = app.plan(
            &selection,
            &Action::Command("collection add 'type Note { text: String }'".into()),
        )?;
        assert_eq!(jobs.len(), 2);
        assert!(jobs[0].args.iter().any(|arg| arg == "alice"));
        assert!(!jobs[1].args.iter().any(|arg| arg == "alice"));
        for snippet in [
            "RUN  one · http://localhost:9181 · alice",
            "SKIP (read-only) readonly",
            "SKIP (duplicate endpoint) alias",
            "SKIP (busy) busy",
            "RUN  two",
        ] {
            assert!(text.contains(snippet));
        }
        assert!(
            app.plan(&selection, &Action::Collections)?
                .1
                .iter()
                .any(|job| job.node.readonly)
        );
        let mutation = Action::Graphql(
            "mutation { add_Note(input:{text:\"one\"}) { _docID } }".into(),
            serde_json::json!({}),
        );
        assert!(
            app.plan(&selection, &mutation)?
                .1
                .iter()
                .all(|job| !job.node.readonly)
        );
        app.states[4].query.signed = true;
        let (_, eligible, preview) = app.plan(&selection, &mutation)?;
        assert!(preview.contains("SKIP (signed mode) two"));
        assert_eq!(eligible.len(), 1);
        app.states[0].query.signed = true;
        app.states[4].query.signed = false;
        assert!(app.plan(&selection, &mutation).is_err());
        app.states[0].query.signed = false;
        app.batch.rows = rows;
        app.batch.complete(jobs[1].id, Ok("second".into()));
        assert!(app.plan(&selection, &mutation).is_err());
        app.batch
            .complete(jobs[0].id, Err(anyhow::anyhow!("offline")));
        assert!(matches!(app.batch.rows[0].outcome, Outcome::Failed(_)));
        assert_eq!(app.batch.reference(), Some((4, "second")));
        Ok(())
    }
}
