//! Non-interactive workspace actions. Resolve the entire plan before any I/O to a node.
#[cfg(test)]
pub(crate) mod live;
use crate::{
    Cli, api,
    app::batch::plan::{Action, CONCURRENCY, Output, Target, mark_members},
    config::{self, Config, Workspace},
    library::{Draft, Library},
    playground::Scenario,
};
use anyhow::{Context, Result, ensure};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub(crate) struct Options {
    /// Select a workspace group (or use -n NAME before run for one node)
    #[arg(long, conflicts_with_all = ["target", "all"])]
    group: Option<String>,
    /// Select an exact profile name; repeat for multiple profiles
    #[arg(long, conflicts_with = "all")]
    target: Vec<String>,
    /// Select every profile (up to 32)
    #[arg(long)]
    all: bool,
    /// Validate and list targets without contacting nodes or launching processes
    #[arg(long, conflicts_with = "approve_writes")]
    dry_run: bool,
    /// Allow CLI, free-form GraphQL and disposable replay; never overrides read-only
    #[arg(long)]
    approve_writes: bool,
    /// Include results and error detail, or exact inputs on dry run. Keep private
    #[arg(long)]
    show_data: bool,
    #[command(subcommand)]
    task: Task,
}

#[derive(clap::Subcommand)]
enum Task {
    #[command(flatten)]
    Single(Step),
    /// Execute a version 1 TOML workflow on the selected profiles
    Workflow { file: PathBuf },
    /// Replay a Network Playground scenario on disposable nodes; no targets
    Replay { file: PathBuf },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Workflow {
    version: u8,
    steps: Vec<Step>,
}

#[derive(clap::Subcommand, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Step {
    /// List visible collections (generated read)
    Collections {},
    /// Execute one quoted DefraDB client command without a shell
    Client { command: String },
    /// Run a query and variables saved with F4 in this workspace
    Query { name: String },
    /// Run an unsigned GraphQL operation with optional JSON variables
    Graphql {
        query: String,
        #[serde(default)]
        #[arg(long, default_value = "{}")]
        variables: String,
    },
}

fn workflow(path: &Path) -> Result<Vec<Step>> {
    const LIMIT: u64 = 256 * 1024;
    let file = File::open(path).context("Cannot open workflow")?;
    ensure!(file.metadata()?.is_file(), "Choose a regular workflow file");
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text)?;
    ensure!(text.len() as u64 <= LIMIT, "Workflow exceeds 256 KiB");
    let flow: Workflow = toml::from_str(&text).map_err(|e| {
        anyhow::anyhow!(
            "Invalid workflow TOML at byte {}",
            e.span().map_or(0, |s| s.start)
        )
    })?;
    ensure!(
        flow.version == 1,
        "Unsupported workflow version; expected 1"
    );
    ensure!(
        (1..=16).contains(&flow.steps.len()),
        "Choose 1–16 workflow steps"
    );
    Ok(flow.steps)
}

struct Plan<'a> {
    action: Action,
    targets: Vec<Target<'a>>,
}

fn prepare<'a>(
    workspace: &'a Workspace,
    marked: &[bool],
    steps: Vec<Step>,
) -> Result<Vec<Plan<'a>>> {
    let mut library = None;
    steps
        .into_iter()
        .enumerate()
        .map(|(index, step)| {
            let build = || -> Result<Plan<'a>> {
                let action = match step {
                    Step::Collections {} => Action::Collections,
                    Step::Client { command } => Action::Command(command),
                    Step::Graphql { query, variables } => {
                        Action::draft(Draft { query, variables })?
                    }
                    Step::Query { name } => {
                        if library.is_none() {
                            library = Some(Library::load(&workspace.path)?);
                        }
                        let draft = library
                            .as_ref()
                            .unwrap()
                            .entries
                            .get(&name)
                            .context("Unknown saved query")?;
                        Action::draft(draft.clone())?
                    }
                };
                let targets = action.targets(&workspace.config.nodes, marked, None)?;
                Ok(Plan { action, targets })
            };
            build().map_err(|e| anyhow::anyhow!("Step {}: {e}", index + 1))
        })
        .collect()
}

fn invalid(out: &mut impl Write, error: anyhow::Error) -> io::Result<ExitCode> {
    emit(
        out,
        json!({"version":1,"status":"invalid","reason":error.to_string()}),
    )?;
    Ok(ExitCode::from(2))
}

fn emit(out: &mut impl Write, record: impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, &record)?;
    writeln!(out)?;
    out.flush()
}

#[derive(Serialize)]
#[serde(untagged)]
enum Data<'a> {
    Result(Output),
    Detail(String),
    Command {
        binary: &'a str,
        args: Vec<String>,
    },
    Graphql {
        query: &'a str,
        variables: &'a serde_json::Value,
    },
}

#[derive(Serialize)]
struct Row<'a> {
    version: u8,
    step: usize,
    action: &'static str,
    name: &'a str,
    url: &'a str,
    readonly: bool,
    may_write: bool,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Data<'a>>,
}

fn failure(error: &anyhow::Error) -> &'static str {
    match error.downcast_ref::<reqwest::Error>() {
        Some(e) if e.is_timeout() => "timeout",
        Some(e) if e.is_connect() => "unreachable",
        _ => "operation failed",
    }
}

impl Options {
    fn select(&self, config: &Config, node: Option<&String>) -> Result<Vec<bool>> {
        let selectors = [
            self.all,
            self.group.is_some(),
            !self.target.is_empty(),
            node.is_some(),
        ];
        let count = selectors.into_iter().filter(|v| *v).count();
        if matches!(self.task, Task::Replay { .. }) {
            ensure!(
                count == 0,
                "Replay uses disposable nodes; omit workspace targets"
            );
            return Ok(vec![]);
        }
        ensure!(
            count == 1,
            "Choose --group, --target, --all or -n NAME before run"
        );
        let mut marked = vec![self.all; config.nodes.len()];
        if !self.all {
            let names = if let Some(group) = &self.group {
                config
                    .groups
                    .get(group)
                    .context("Unknown workspace group")?
                    .as_slice()
            } else if let Some(name) = node {
                std::slice::from_ref(name)
            } else {
                &self.target
            };
            mark_members(&mut marked, &config.nodes, names);
            ensure!(
                marked.iter().filter(|m| **m).count() == names.len(),
                "Unknown or repeated target"
            );
        }
        Ok(marked)
    }

    pub(crate) async fn run(self, cli: Cli) -> Result<ExitCode> {
        let mut out = io::BufWriter::new(io::stdout().lock());
        Ok(self.execute(cli, &mut out).await?)
    }

    async fn execute(self, cli: Cli, out: &mut impl Write) -> io::Result<ExitCode> {
        let load = || -> Result<_> {
            ensure!(
                !cli.check
                    && !cli.init
                    && !cli.migrate_config
                    && cli.playground.is_none()
                    && cli.extensions.is_none()
                    && !cli.notify_updates
                    && !cli.check_update,
                "Do not combine run with --check, --init, --migrate-config, --playground, --extensions or update checks"
            );
            let implicit = cli.config.is_none();
            let path = match cli.config {
                Some(path) => path,
                None => config::default_path()?,
            };
            let workspace =
                Workspace::load(path, implicit && matches!(self.task, Task::Replay { .. }))?;
            let marked = self.select(&workspace.config, cli.node.as_ref())?;
            Ok((workspace, marked))
        };
        let (workspace, marked) = match load() {
            Ok(input) => input,
            Err(e) => return invalid(out, e),
        };
        let config = &workspace.config;
        let steps = match self.task {
            Task::Replay { ref file } => {
                return match Scenario::load(file) {
                    Ok(scenario) => self.replay(scenario, &config.binary, out).await,
                    Err(e) => invalid(out, e),
                };
            }
            Task::Workflow { file } => workflow(&file),
            Task::Single(step) => Ok(vec![step]),
        };
        let plans = match steps.and_then(|steps| prepare(&workspace, &marked, steps)) {
            Ok(plans) => plans,
            Err(e) => return invalid(out, e),
        };
        let block = if plans
            .iter()
            .any(|p| p.targets.iter().all(|t| t.skip.is_some()))
        {
            Some("no eligible targets for a step")
        } else if !self.dry_run
            && !self.approve_writes
            && plans.iter().any(|p| p.action.may_write())
        {
            Some("requires --approve-writes")
        } else {
            None
        };
        let client = match (!self.dry_run && block.is_none())
            .then(api::client)
            .transpose()
        {
            Ok(client) => client,
            Err(e) => return invalid(out, e),
        };
        let mut failed = false;
        for (index, Plan { action, targets }) in plans.into_iter().enumerate() {
            let action = &action;
            let client = client.as_ref();
            let stopped = failed;
            let mut rows = stream::iter(targets)
                .map(|target| async move {
                    let node = target.node;
                    let mut row = Row {
                        version: 1,
                        step: index + 1,
                        action: match action {
                            Action::Collections => "collections",
                            Action::Command(_) => "client",
                            Action::Graphql(..) => "graphql",
                        },
                        name: &node.name,
                        url: &node.url,
                        readonly: node.readonly,
                        may_write: action.may_write(),
                        status: "skipped",
                        reason: target.skip,
                        data: None,
                    };
                    if target.skip.is_some() {
                        return row;
                    }
                    if let Some(reason) = block {
                        row.status = "blocked";
                        row.reason = Some(reason);
                    } else if stopped {
                        row.status = "not_run";
                        row.reason = Some("earlier step failed");
                    } else if let Some(client) = client {
                        match action.run(client, &config.binary, node, &target.args).await {
                            Ok(data) => {
                                row.status = "ok";
                                if self.show_data {
                                    row.data = Some(Data::Result(data));
                                }
                            }
                            Err(error) => {
                                row.status = "failed";
                                row.reason = Some(failure(&error));
                                if self.show_data {
                                    row.data = Some(Data::Detail(format!("{error:#}")));
                                }
                            }
                        }
                    } else {
                        row.status = "planned";
                        if self.show_data {
                            row.data = match action {
                                Action::Collections => None,
                                Action::Command(_) => Some(Data::Command {
                                    binary: &config.binary,
                                    args: target.args,
                                }),
                                Action::Graphql(query, variables) => {
                                    Some(Data::Graphql { query, variables })
                                }
                            };
                        }
                    }
                    row
                })
                .buffered(CONCURRENCY);
            while let Some(row) = rows.next().await {
                failed |= row.status == "failed";
                emit(out, row)?;
            }
        }
        if let Some(reason) = block {
            emit(out, json!({"version":1,"status":"blocked","reason":reason}))?;
            return Ok(ExitCode::from(2));
        }
        Ok(if failed {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        })
    }

    async fn replay(
        &self,
        scenario: Scenario,
        binary: &str,
        out: &mut impl Write,
    ) -> io::Result<ExitCode> {
        let mut record =
            json!({"version":1,"action":"replay","scenario":scenario,"may_write":true});
        let code = if self.dry_run {
            record["status"] = json!("planned");
            if self.show_data {
                record["binary"] = json!(binary);
            }
            ExitCode::SUCCESS
        } else if !self.approve_writes {
            record["status"] = json!("blocked");
            record["reason"] = json!("requires --approve-writes");
            ExitCode::from(2)
        } else {
            match scenario.replay(binary).await {
                Ok(parents) => {
                    record["status"] = json!("ok");
                    record["verified_parents"] = json!(parents);
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    record["status"] = json!("failed");
                    record["reason"] = json!(error.to_string());
                    if self.show_data {
                        record["data"] = json!(format!("{error:#}"));
                    }
                    ExitCode::FAILURE
                }
            }
        };
        emit(out, record)?;
        Ok(code)
    }
}
