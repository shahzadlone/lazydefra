mod cluster;
mod run;
mod scenario;

use crate::app::{Mode, input::scroll_report};
use anyhow::{Context, Result, bail, ensure};
use crossterm::event::KeyCode::{self, *};
pub use run::Phase;
use run::Run;
pub(crate) use scenario::Scenario;
use scenario::{Storage, Topology};
use std::{
    fmt::Write,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::oneshot, task::JoinHandle};

pub const STAR: &str = include_str!("../examples/scenarios/star.toml");
const HUB: &str = include_str!("../examples/scenarios/hub.toml");
const EXPORT: &str = "lazydefra-replay.toml";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Start,
    Partition,
    Write,
    Connect,
    Reset,
    Remove,
    Export,
    Replay,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Start => "Start and seed",
            Self::Partition => "Partition",
            Self::Write => "Concurrent writes",
            Self::Connect => "Reconnect and merge",
            Self::Reset => "Reset and seed again",
            Self::Remove => "Stop and remove",
            Self::Export => "Export scenario",
            Self::Replay => "Replay all four steps",
        }
    }
}

struct Job {
    cancel: Option<oneshot::Sender<()>>,
    action: Action,
    task: JoinHandle<(Option<Run>, Result<()>)>,
}

pub struct Dialog {
    scenario: Scenario,
    binary: String,
    pub summary: String,
    pub report: String,
    pub scroll: (usize, u16),
    pub status: String,
    pub failed: bool,
    pub builtin: bool,
    run: Option<Run>,
    review: Option<Action>,
    job: Option<Job>,
}

impl Scenario {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let mut text = String::new();
        let file = std::fs::File::open(path).context("Cannot open playground scenario")?;
        ensure!(file.metadata()?.is_file(), "Choose a regular scenario file");
        file.take(16 * 1024 + 1).read_to_string(&mut text)?;
        Self::parse(&text)
    }

    pub(crate) async fn replay(&self, binary: &str) -> Result<[String; 2]> {
        let mut run = Run::new(binary)?;
        let result = tokio::select! {
            biased;
            _ = tokio::signal::ctrl_c() => Err(anyhow::anyhow!("Run interrupted")),
            _ = crate::termination() => Err(anyhow::anyhow!("Run interrupted")),
            result = tokio::time::timeout(Duration::from_secs(100), execute(&mut run, self, Action::Replay)) =>
                result.context("Experiment timed out; no retry").and_then(|r| r),
        };
        let branches = run.branches.take();
        run.close().await.context("Playground cleanup failed")?;
        result?;
        branches.context("Missing verified branches")
    }
}

impl Dialog {
    pub fn from_file(path: &Path, binary: &str) -> Result<Self> {
        Ok(Self::from_scenario(Scenario::load(path)?, binary, false))
    }

    pub fn new(text: &str, binary: &str, builtin: bool) -> Result<Self> {
        Ok(Self::from_scenario(Scenario::parse(text)?, binary, builtin))
    }

    fn from_scenario(scenario: Scenario, binary: &str, builtin: bool) -> Self {
        let summary = format!(
            "{} nodes · {:?} · {:?} · seed {} · {} Notes",
            scenario.nodes, scenario.topology, scenario.storage, scenario.seed, scenario.fixtures
        );
        let mut dlg = Self {
            scenario,
            binary: binary.into(),
            summary,
            report: String::new(),
            scroll: (0, 0),
            status: String::new(),
            failed: false,
            builtin,
            run: None,
            review: None,
            job: None,
        };
        dlg.describe();
        dlg
    }

    pub fn phase(&self) -> Option<Phase> {
        self.run.as_ref().map(|r| r.phase)
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn reviewing(&self) -> bool {
        self.review.is_some()
    }

    fn describe(&mut self) {
        let s = &self.scenario;
        let n = s.nodes;
        self.scroll = (0, 0);
        let text = &mut self.report;
        text.clear();
        if self.review == Some(Action::Export) {
            let _ = write!(
                text,
                "Write ./{EXPORT} without replacing a file.\nOnly this recipe and instructions, no runtime data:\n\n{}",
                toml::to_string(s).unwrap()
            );
            return;
        }
        if let Some(r) = &self.run {
            let _ = writeln!(text, "First Note · {}", r.document());
            let _ = writeln!(
                text,
                "Node   Loopback endpoint      Head suffix · checkpoint"
            );
            for (node, row) in r.nodes().iter().zip(&r.tips) {
                let cid = &row[0];
                let _ = writeln!(
                    text,
                    "{:<6} {:<22} {}",
                    node.name,
                    node.url.trim_start_matches("http://"),
                    &cid[cid.len() - 16..]
                );
            }
            if let Some([a, b]) = &r.branches {
                let _ = writeln!(text, "west  {}\neast  {}", a, b);
            }
            if r.phase == Phase::Merged {
                let _ = writeln!(text, "merge {}", r.tips[0][0]);
            }
        }
        if matches!(self.review, Some(Action::Remove | Action::Reset)) {
            text.insert_str(
                0,
                "Stop owned children and delete this run's temporary data.\n",
            );
        }
        if self.run.is_none() || self.review == Some(Action::Reset) {
            let _ = writeln!(
                text,
                "New private loopback nodes · development · no keyring\nNo workspace endpoints or data directories.\nCLI: {}\n{}",
                self.binary, s.schema
            );
            let _ = writeln!(
                text,
                "Seed n1 · revision 0 · {} through {}",
                s.fixture(0),
                s.fixture(s.fixtures - 1)
            );
            text.push_str(if s.topology == Topology::Hub {
                "Pinc hub · open locally · subscribe all to Note\n"
            } else {
                "Direct star · push Note from n1 to each peer\n"
            });
        }
        if self.review != Some(Action::Remove) {
            let _ = writeln!(
                text,
                "\np  Cut routes to n{n}; halt replication and check links.\nw  First Note: n1 text = west, n{n} text = east.\nc  Replay n{n} to n1; merge revision = 1; push to all."
            );
        }
    }

    fn next(&self) -> Option<Action> {
        match self.phase() {
            None => Some(Action::Start),
            Some(Phase::Ready) => Some(Action::Partition),
            Some(Phase::Isolated) => Some(Action::Write),
            Some(Phase::Diverged) => Some(Action::Connect),
            Some(Phase::Merged) => None,
        }
    }

    // Return true only when leaving a playground with no owned resources.
    pub fn key(&mut self, key: KeyCode) -> bool {
        if let Some(job) = &mut self.job {
            if key == Esc
                && let Some(tx) = job.cancel.take()
            {
                let _ = tx.send(());
                self.status = "Stopping owned children…".into();
            }
            return false;
        }
        if let Some(action) = self.review {
            match key {
                Char('y') => self.launch(action),
                Esc | Char('n') => {
                    self.review = None;
                    self.describe();
                }
                _ => scroll_report(key, &mut self.scroll),
            }
            return false;
        }
        let action = match key {
            Esc | Char('q') if self.run.is_none() => return true,
            Char('t') if self.run.is_none() && self.builtin => {
                let text = if self.scenario.topology == Topology::Star {
                    HUB
                } else {
                    STAR
                };
                *self = Self::new(text, &self.binary, true).expect("built-in scenario");
                return false;
            }
            Char('e') => Some(Action::Export),
            Char('a') if self.run.is_none() => Some(Action::Replay),
            Char('r') if self.run.is_some() => Some(Action::Reset),
            Esc | Char('q' | 'd') if self.run.is_some() => Some(Action::Remove),
            Char(c @ ('s' | 'p' | 'w' | 'c')) => self.next().filter(|a| {
                matches!(
                    (c, a),
                    ('s', Action::Start)
                        | ('p', Action::Partition)
                        | ('w', Action::Write)
                        | ('c', Action::Connect)
                )
            }),
            _ => None,
        };
        if action.is_some() {
            self.review = action;
            self.describe();
        } else {
            scroll_report(key, &mut self.scroll);
        }
        false
    }

    pub fn prompt(&self) -> Option<&'static str> {
        self.review.map(Action::label)
    }

    fn launch(&mut self, action: Action) {
        self.review = None;
        self.failed = false;
        self.status = format!("{}…", action.label());
        let (tx, rx) = oneshot::channel();
        let scenario = self.scenario.clone();
        let binary = self.binary.clone();
        let mut current = self.run.take();
        let task = tokio::spawn(async move {
            if action == Action::Export {
                let result =
                    tokio::task::spawn_blocking(move || scenario.export(&PathBuf::from(EXPORT)))
                        .await
                        .map_err(anyhow::Error::from)
                        .and_then(|r| r);
                return (current, result);
            }
            if matches!(action, Action::Remove | Action::Reset)
                && let Some(old) = current.take()
                && let Err(e) = old.close().await
            {
                return (None, Err(e));
            }
            if action == Action::Remove {
                return (None, Ok(()));
            }
            let mut run = match current.map(Ok).unwrap_or_else(|| Run::new(&binary)) {
                Ok(run) => run,
                Err(e) => return (None, Err(e)),
            };
            let result = tokio::select! {
                biased;
                _=rx=>Err(anyhow::anyhow!("Run interrupted")),
                result=tokio::time::timeout(Duration::from_secs(100),execute(&mut run,&scenario,action))=>result.context("Experiment timed out; no retry").and_then(|r|r),
            };
            if let Err(e) = result {
                return (
                    None,
                    match run.close().await {
                        Ok(()) => Err(e.context("Run removed")),
                        Err(cleanup) => Err(cleanup.context(format!("Cleanup failed after {e:#}"))),
                    },
                );
            }
            (Some(run), Ok(()))
        });
        self.job = Some(Job {
            action,
            cancel: (!matches!(action, Action::Export | Action::Remove)).then_some(tx),
            task,
        });
    }

    async fn finish(&mut self) -> Result<()> {
        let job = self.job.as_mut().context("No active experiment")?;
        let action = job.action;
        let outcome = (&mut job.task).await;
        self.job = None;
        let (run, result) = outcome?;
        self.run = run;
        self.describe();
        self.failed = result.is_err();
        self.status = match result {
            Err(e) => {
                self.report.insert_str(0, &format!("{e:#}\n\n"));
                "Failed · see details below".into()
            }
            Ok(()) if action == Action::Export => format!("Saved ./{EXPORT}"),
            Ok(()) => match self.phase() {
                None => "Removed · owned children and temporary roots cleared".into(),
                Some(Phase::Ready) => "Seeded · all fixture heads match".into(),
                Some(Phase::Isolated) => "Partition observed · no crossing links or pushes".into(),
                Some(Phase::Diverged) => "Diverged · two distinct branches observed".into(),
                Some(Phase::Merged) => format!(
                    "Converged · {} nodes · {} Notes · verified two parents",
                    self.scenario.nodes, self.scenario.fixtures
                ),
            },
        };
        Ok(())
    }

    pub async fn shutdown(&mut self) -> Result<()> {
        if let Some(job) = &mut self.job {
            drop(job.cancel.take());
            self.finish().await?;
        }
        if let Some(run) = self.run.take() {
            run.close().await?;
        }
        Ok(())
    }
}

async fn execute(run: &mut Run, s: &Scenario, action: Action) -> Result<()> {
    match action {
        Action::Start | Action::Reset => run.start(s).await,
        Action::Partition => run.partition(s).await,
        Action::Write => run.write().await,
        Action::Connect => run.reconnect(s).await,
        Action::Replay => {
            run.start(s).await.context("Seed")?;
            run.partition(s).await.context("Partition")?;
            run.write().await.context("Write")?;
            run.reconnect(s).await.context("Reconnect")
        }
        _ => bail!("Not an experiment step"),
    }
}

#[cfg(test)]
pub(crate) async fn exercise(binary: &str, pinc: bool) -> Result<()> {
    let scenario = Scenario::parse(if pinc { HUB } else { STAR })?;
    scenario.replay(binary).await?;
    eprintln!(
        "Playground: {:?}, {} nodes, two branches, verified merge and {} matching fixture heads per node",
        scenario.topology, scenario.nodes, scenario.fixtures
    );
    Ok(())
}

// Waiting on a JoinHandle by reference is cancellation-safe in select!.
pub async fn completed(mode: &mut Mode) -> Result<()> {
    match mode {
        Mode::Playground(d) if d.busy() => d.finish().await,
        _ => std::future::pending().await,
    }
}
