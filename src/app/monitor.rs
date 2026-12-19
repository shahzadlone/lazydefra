use super::*;
use crate::{
    api::{capabilities, metrics},
    process::resources,
};
use crossterm::event::{Event, KeyCode::*, KeyEvent};
use serde_json::json;
use std::{
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tui_input::backend::crossterm::EventHandler;

pub const WINDOW: usize = 24;
pub type Checks = Vec<(&'static str, &'static str)>;

pub struct Probe {
    pub at: Instant,
    pub latency_ms: Option<u128>,
}

pub struct Reading {
    pub at: Instant,
    pub counters: metrics::Counters,
    pub process: Option<resources::Sample>,
}

pub enum Report {
    Sample(Reading),
    Checks(Checks),
}

#[derive(Default)]
pub enum Page {
    #[default]
    Summary,
    Activity,
    Filter,
    Checks,
    Preview {
        file: PathBuf,
        text: String,
    },
}

#[derive(Default)]
pub struct Monitor {
    pub focus: usize,
    pub page: Page,
    pub paused: bool,
    pub filter: Input,
    pub scroll: (usize, u16),
    pub reading: Option<Reading>,
    pub checks: Option<(Instant, Checks)>,
    task: Option<JoinHandle<()>>,
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Monitor {
    pub fn loading(&self) -> bool {
        self.task.is_some()
    }

    fn cancel(&mut self) {
        if let Some(job) = self.task.take() {
            job.abort();
        }
    }

    fn open(&mut self, page: Page) {
        self.scroll = (0, 0);
        self.page = page;
    }

    // Construct from an allowlist of measured numbers and compile-time labels.
    // Never serialize the workspace, raw responses, messages or CLI output.
    fn diagnostics(&self, state: &State, now: u64) -> String {
        let health: Vec<_> = state
            .probes
            .iter()
            .map(|p| {
                json!({
                    "age_seconds": p.at.elapsed().as_secs(), "online": p.latency_ms.is_some(),
                    "probe_ms": p.latency_ms,
                })
            })
            .collect();
        let metrics = self.reading.as_ref().map(|r| {
            json!({
                "age_seconds":r.at.elapsed().as_secs(), "sync_status":r.counters,
                "owned_process":r.process.map(|p| json!({"rss_kib":p.rss_kib,"cpu_ms":p.cpu_ms}))
            })
        });
        let checks = self.checks.as_ref().map(|(at, rows)| {
            json!({
                "age_seconds":at.elapsed().as_secs(), "results":rows
            })
        });
        serde_json::to_string_pretty(&json!({
            "lazydefra":env!("CARGO_PKG_VERSION"), "os":std::env::consts::OS,
            "arch":std::env::consts::ARCH,"captured_unix_seconds":now,
            "health_oldest_first":health, "metrics":metrics, "capabilities":checks,
        }))
        .unwrap()
    }
}

fn export(file: PathBuf, text: String) -> Result<()> {
    let dir = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(text.as_bytes())?;
    temp.persist_noclobber(file)?;
    Ok(())
}

impl App {
    pub(super) fn open_monitor(&mut self) {
        let mut monitor = Box::<Monitor>::default();
        monitor.focus = self.selected;
        self.mode = Mode::Monitor(monitor);
        self.sample_monitor(false);
    }

    pub fn monitoring_paused(&self) -> bool {
        matches!(&self.mode, Mode::Monitor(m) if m.paused)
    }

    pub fn sample_monitor(&mut self, manual: bool) {
        let Mode::Monitor(m) = &mut self.mode else {
            return;
        };
        if m.loading() || (!manual && m.paused) || !matches!(m.page, Page::Summary) {
            return;
        }
        let state = &self.states[m.focus];
        let source = state.resources.clone();
        let (node, client, tx, id) = (
            self.workspace.config.nodes[m.focus].clone(),
            self.client.clone(),
            self.tx.clone(),
            state.id,
        );
        self.resolution += 1;
        let token = self.resolution;
        m.task = Some(tokio::spawn(async move {
            let at = Instant::now();
            let (counters, process) = tokio::join!(metrics::counters(&client, &node), async {
                source?.sample().await
            });
            let report = Report::Sample(Reading {
                at,
                counters,
                process,
            });
            let _ = tx.send(Message(id, Update::Monitor(token, report))).await;
        }));
    }

    pub(super) fn monitor_received(&mut self, token: u64, report: Report) {
        if let Mode::Monitor(m) = &mut self.mode
            && self.resolution == token
            && m.loading()
        {
            m.task = None;
            match report {
                Report::Sample(reading) => m.reading = Some(reading),
                Report::Checks(rows) => m.checks = Some((Instant::now(), rows)),
            }
        }
    }

    pub(super) fn monitor_key(&mut self, mut m: Box<Monitor>, key: KeyEvent) {
        let mut refresh = false;
        match (&m.page, key.code) {
            (Page::Filter, Enter | Esc) => m.open(Page::Activity),
            (Page::Filter, _) => {
                m.filter.handle_event(&Event::Key(key));
            }
            (Page::Summary, Esc) => {
                if m.paused {
                    self.probe();
                }
                return;
            }
            (_, Esc) => {
                m.cancel();
                m.open(Page::Summary);
                refresh = !m.paused;
            }
            (Page::Summary, Tab | Down | Char('j') | BackTab | Up | Char('k')) => {
                let count = self.states.len();
                let next = matches!(key.code, Tab | Down | Char('j'));
                m.focus = (m.focus + if next { 1 } else { count - 1 }) % count;
                m.cancel();
                m.reading = None;
                m.checks = None;
                m.filter = Input::default();
                refresh = !m.paused;
            }
            (Page::Summary, Char('p')) => {
                m.paused = !m.paused;
                if m.paused {
                    m.cancel();
                    while let Some(id) = self.pending_probes.pop_front() {
                        if let Some(index) = self.profile_index(id) {
                            self.states[index].probing = false;
                        }
                    }
                } else {
                    self.probe();
                    refresh = true;
                }
            }
            (Page::Summary, Char('r')) => {
                self.probe();
                refresh = true;
            }
            (Page::Summary, Char('a')) => m.open(Page::Activity),
            (Page::Summary | Page::Activity, Char('/')) => m.open(Page::Filter),
            (Page::Summary, Char('c')) => {
                m.cancel();
                m.open(Page::Checks);
                m.checks = None;
                self.resolution += 1;
                let token = self.resolution;
                let node = self.workspace.config.nodes[m.focus].clone();
                let binary = self.workspace.config.binary.clone();
                let (id, client, tx) = (
                    self.states[m.focus].id,
                    self.client.clone(),
                    self.tx.clone(),
                );
                m.task = Some(tokio::spawn(async move {
                    let rows = capabilities::inspect(&client, &node, &binary).await;
                    let _ = tx
                        .send(Message(id, Update::Monitor(token, Report::Checks(rows))))
                        .await;
                }));
            }
            (Page::Summary, Char('d')) => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let file = self
                    .workspace
                    .path
                    .with_added_extension(format!("diagnostics-{now}.json"));
                let text = m.diagnostics(&self.states[m.focus], now);
                m.open(Page::Preview { file, text });
            }
            (Page::Preview { .. }, Char('y')) => {
                let Page::Preview { file, text } = std::mem::take(&mut m.page) else {
                    unreachable!()
                };
                let (tx, id) = (self.tx.clone(), self.states[m.focus].id);
                tokio::task::spawn_blocking(move || {
                    let result = export(file, text);
                    let _ = tx.blocking_send(Message(id, Update::Diagnostics(result)));
                });
                self.notice = "Saving reviewed diagnostics…".into();
                refresh = !m.paused;
            }
            (Page::Summary, _) => (),
            (_, code) => input::scroll_report(code, &mut m.scroll),
        }
        self.mode = Mode::Monitor(m);
        if refresh {
            self.sample_monitor(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn removing_active_and_queued_profiles_keeps_the_rest_observable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profiles.toml");
        let offline = tokio::net::TcpSocket::new_v4()?;
        offline.bind(([127, 0, 0, 1], 0).into())?;
        let url = offline.local_addr()?;
        let profiles: String = (0..12)
            .map(|i| format!("[[nodes]]\nname='n{i}'\nurl='http://{url}'\n"))
            .collect();
        std::fs::write(&path, profiles)?;
        let (tx, mut rx) = mpsc::channel(32);
        let mut app = App::new(Workspace::load(path, false)?, None, tx)?;
        app.probe();
        app.probe();
        for key in [Char('d'), Char('y'), PageDown, Char('d'), Char('y')] {
            app.key(key.into());
        }
        tokio::time::timeout(std::time::Duration::from_secs(6), async {
            while app.states.iter().any(|s| s.health.is_none()) {
                app.receive(rx.recv().await.unwrap());
            }
        })
        .await?;
        assert_eq!(app.node().name, "n10");
        assert!(
            app.states
                .iter()
                .all(|s| s.probes.len() == 1 && matches!(s.health, Some(Err(_))))
        );
        Ok(())
    }

    #[test]
    fn bundle_excludes_free_text_and_never_overwrites() -> Result<()> {
        let mut state = State {
            output: "private document".into(),
            identity: Some("private identity".into()),
            health: Some(Err("private path".into())),
            ..State::default()
        };
        state.log("private log".into());
        state.query.operation.set("query { private }");
        state.query.variables.set(r#"{"token":"private variable"}"#);
        state.probes.push_back(Probe {
            at: Instant::now(),
            latency_ms: None,
        });
        let text = Monitor::default().diagnostics(&state, 1);
        assert!(!text.contains("private"));
        let data: serde_json::Value = serde_json::from_str(&text)?;
        assert_eq!(data["health_oldest_first"][0]["online"], false);
        assert!(data["health_oldest_first"][0]["probe_ms"].is_null());
        let dir = tempfile::tempdir()?;
        let dest = dir.path().join("report");
        export(dest.clone(), text.clone())?;
        assert!(export(dest.clone(), "replaced".into()).is_err());
        assert_eq!(std::fs::read_to_string(dest)?, text);
        Ok(())
    }
}
