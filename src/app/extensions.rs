use super::{App, Mode, input::scroll_report};
use crate::extensions::{Access, Kind, Spec, Status};
use anyhow::{Result, anyhow};
use crossterm::event::KeyCode::{self, *};
use std::{fmt::Write, sync::Arc};
use tokio::{sync::oneshot, task::JoinHandle};

#[derive(Default)]
pub struct Extensions {
    pub entries: Vec<Entry>,
    pub error: Option<String>,
    job: Option<Job>,
}

pub struct Entry {
    pub spec: Arc<Spec>,
    enabled_for: Option<usize>,
    pub failed: bool,
}

struct Job {
    cancel: Option<oneshot::Sender<()>>,
    task: JoinHandle<Result<String>>,
}

type Scroll = (usize, u16);

pub enum Dialog {
    Menu(usize),
    Review {
        index: usize,
        text: String,
        input: Option<String>,
        scroll: Scroll,
    },
    Running(usize),
    Output {
        index: usize,
        text: String,
        scroll: Scroll,
    },
}

impl Extensions {
    pub fn new(specs: Vec<Spec>) -> Self {
        Self {
            entries: specs
                .into_iter()
                .map(|spec| Entry {
                    spec: Arc::new(spec),
                    enabled_for: None,
                    failed: false,
                })
                .collect(),
            ..Self::default()
        }
    }

    pub async fn completed(&mut self) -> Result<String> {
        let Some(job) = self.job.as_mut() else {
            return std::future::pending().await;
        };
        let result = (&mut job.task).await;
        self.job = None;
        result.map_err(|_| anyhow!("Extension task failed"))?
    }

    pub fn cancel(&mut self) {
        if let Some(cancel) = self.job.as_mut().and_then(|j| j.cancel.take()) {
            let _ = cancel.send(());
        }
    }

    pub async fn shutdown(&mut self) {
        self.cancel();
        if let Some(job) = self.job.take() {
            let _ = job.task.await;
        }
    }
}

impl Entry {
    pub fn enabled(&self, app: &App) -> bool {
        self.enabled_for == Some(app.state().id)
    }

    pub fn kind(&self) -> &'static str {
        match self.spec.kind {
            Kind::Panel => "Panel",
            Kind::Command => "Command",
        }
    }

    pub fn access(&self) -> &'static str {
        match self.spec.access {
            Access::None => "None · no node data",
            Access::Status => "Status · health, latency, read-only, managed",
            Access::Endpoint => "Endpoint · HTTP(S) origin only",
        }
    }

    fn review(&self, app: &App, index: usize, input: Option<String>) -> Dialog {
        let mut text = format!(
            "{} · {} · v1\nProfile: {}\nAccess: {}\nRuns as your OS user · NOT sandboxed\nNo inherited environment or workspace directory\n\nExecutable: {:?}\n",
            self.kind(),
            self.spec.name,
            app.node().name,
            self.access(),
            self.spec.executable
        );
        for (i, arg) in self.spec.args.iter().enumerate() {
            writeln!(text, "Argument {}: {arg:?}", i + 1).unwrap();
        }
        if let Some(input) = &input {
            write!(text, "\nCommand may write. Exact stdin:\n{input}").unwrap();
        } else {
            if self.spec.access == Access::Endpoint {
                writeln!(text, "Endpoint: {}", app.node().url).unwrap();
            }
            text.push_str("\nEnable for this profile only · replaces any prior grant.\nNothing runs until you open it.");
        }
        Dialog::Review {
            index,
            text,
            input,
            scroll: (0, 0),
        }
    }
}

impl App {
    fn extension_input(&self, index: usize) -> Result<String> {
        let state = self.state();
        let status = Status {
            online: state.health.as_ref().map(|health| health.is_ok()),
            latency_ms: state.probes.back().and_then(|p| p.latency_ms),
            readonly: self.node().readonly,
            managed: self.node().rootdir.is_some(),
        };
        self.extensions.entries[index]
            .spec
            .request(status, &self.node().url)
    }

    fn launch_extension(&mut self, index: usize, input: String) -> Dialog {
        let entry = &self.extensions.entries[index];
        if !entry.enabled(self)
            || self.state().busy
            || (self.node().readonly && entry.spec.kind == Kind::Command)
        {
            self.notice = "Extension unavailable for this profile".into();
            return Dialog::Menu(index);
        }
        let spec = Arc::clone(&entry.spec);
        let (cancel, stop) = oneshot::channel();
        let task = tokio::spawn(async move { spec.run(input, stop).await });
        self.extensions.job = Some(Job {
            cancel: Some(cancel),
            task,
        });
        self.current().busy = true;
        Dialog::Running(index)
    }

    fn open_extension(&mut self, index: usize) -> Dialog {
        let entry = &self.extensions.entries[index];
        if self.node().readonly && entry.spec.kind == Kind::Command {
            self.notice = "Read-only profile · commands disabled".into();
            return Dialog::Menu(index);
        }
        if !entry.enabled(self) {
            return entry.review(self, index, None);
        }
        match self.extension_input(index) {
            Ok(input) if entry.spec.kind == Kind::Command => entry.review(self, index, Some(input)),
            Ok(input) => self.launch_extension(index, input),
            Err(e) => {
                self.notice = e.to_string();
                Dialog::Menu(index)
            }
        }
    }

    pub(super) fn extension_key(&mut self, mut dialog: Dialog, key: KeyCode) {
        let next = match &mut dialog {
            Dialog::Menu(i) => match key {
                Esc => return,
                _ if self.extensions.entries.is_empty() => dialog,
                Char('j') | Down => Dialog::Menu((*i + 1).min(self.extensions.entries.len() - 1)),
                Char('k') | Up => Dialog::Menu(i.saturating_sub(1)),
                Enter => self.open_extension(*i),
                Char('d') if self.extensions.entries[*i].enabled(self) => {
                    self.extensions.entries[*i].enabled_for = None;
                    self.notice = "Extension disabled".into();
                    dialog
                }
                _ => dialog,
            },
            Dialog::Review {
                index,
                input,
                scroll,
                ..
            } => match key {
                Esc | Char('n') => Dialog::Menu(*index),
                Char('y') => {
                    if let Some(input) = input.take() {
                        self.launch_extension(*index, input)
                    } else {
                        let id = self.state().id;
                        let entry = &mut self.extensions.entries[*index];
                        entry.enabled_for = Some(id);
                        entry.failed = false;
                        self.notice = "Enabled · Enter to open".into();
                        Dialog::Menu(*index)
                    }
                }
                _ => {
                    scroll_report(key, scroll);
                    dialog
                }
            },
            Dialog::Running(_) => {
                if key == Esc {
                    self.extensions.cancel();
                }
                dialog
            }
            Dialog::Output { index, scroll, .. } => match key {
                Esc => Dialog::Menu(*index),
                Char('r')
                    if self.extensions.entries[*index].spec.kind == Kind::Panel
                        && self.extensions.entries[*index].enabled(self) =>
                {
                    self.open_extension(*index)
                }
                _ => {
                    scroll_report(key, scroll);
                    dialog
                }
            },
        };
        self.mode = Mode::Extensions(next);
    }

    pub fn extension_finished(&mut self, result: Result<String>) {
        // Running is modal: even Ctrl-C waits for the child before leaving the profile.
        let Mode::Extensions(Dialog::Running(index)) = self.mode else {
            unreachable!()
        };
        self.current().busy = false;
        let entry = &mut self.extensions.entries[index];
        let text = match result {
            Ok(text) => text,
            Err(reason) => {
                entry.enabled_for = None;
                entry.failed = true;
                let mut message = format!(
                    "Extension disabled · {reason}\n\nEsc returns to your extensions. Review before enabling again."
                );
                if entry.spec.kind == Kind::Command {
                    message
                        .push_str("\nThe command may have made changes. Check before repeating.");
                }
                message
            }
        };
        self.mode = Mode::Extensions(Dialog::Output {
            index,
            text,
            scroll: (0, 0),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Workspace;
    use std::{fs, path::Path};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn approvals_are_profile_bound_and_failures_release_the_workspace() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("workspace.toml");
        fs::write(
            &path,
            r#"
[[nodes]]
name="one"
url="http://localhost:9181"
[[nodes]]
name="two"
url="http://localhost:9182"
readonly=true
"#,
        )?;
        let (tx, _rx) = mpsc::channel(1);
        let mut app = App::new(Workspace::load(path, false)?, None, tx)?;
        let mut specs = crate::extensions::load(Path::new("examples/extensions/desk.toml"))?;
        specs[1].executable = tmp.path().join("absent.exe");
        app.extensions = Extensions::new(specs);
        app.current().output = "keep my query".into();
        let keys = |app: &mut App, input: &[KeyCode]| {
            for &key in input {
                assert!(!app.key(key.into()));
            }
        };
        keys(
            &mut app,
            &[
                F(11),
                Enter,
                Char('y'),
                Down,
                Enter,
                Char('y'),
                Enter,
                Esc,
                Esc,
            ],
        );
        assert!(!app.state().busy);
        assert!(app.extensions.entries[1].enabled(&app));
        app.selected = 1;
        keys(&mut app, &[F(11), Enter]);
        assert!(matches!(
            app.mode,
            Mode::Extensions(Dialog::Review { input: None, .. })
        ));
        keys(&mut app, &[Esc, Down, Enter]);
        assert!(app.notice.contains("Read-only"));
        keys(&mut app, &[Esc]);
        app.selected = 0;
        keys(&mut app, &[F(11), Down, Enter]);
        assert!(matches!(
            app.mode,
            Mode::Extensions(Dialog::Review { input: Some(_), .. })
        ));
        keys(&mut app, &[Char('y')]);
        let result = app.extensions.completed().await;
        app.extension_finished(result);
        assert!(!app.extensions.entries[1].enabled(&app));
        assert!(app.extensions.entries[0].enabled(&app));
        assert!(!app.state().busy);
        assert_eq!(app.state().output, "keep my query");
        keys(&mut app, &[Esc, Enter]);
        assert!(matches!(
            app.mode,
            Mode::Extensions(Dialog::Review { input: None, .. })
        ));
        keys(&mut app, &[Esc, Esc, Char('?')]);
        assert!(matches!(app.mode, Mode::Help));
        Ok(())
    }
}
