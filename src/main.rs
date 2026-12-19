mod api;
mod app;
mod automation;
mod config;
mod editor;
mod extensions;
mod library;
mod playground;
mod process;
mod ui;

use std::{
    io::{self, IsTerminal},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

use anyhow::{Result, ensure};
use clap::Parser;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyEventKind,
};
use futures_util::StreamExt;
use tokio::{sync::mpsc, time};

use app::App;
use config::Workspace;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Use a specific TOML workspace
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Select a node by name at startup
    #[arg(short, long, conflicts_with = "init")]
    node: Option<String>,
    /// Open a disposable Network Playground scenario instead of workspace nodes
    #[arg(long,value_name="FILE",conflicts_with_all=["init","node"])]
    playground: Option<PathBuf>,
    /// Load an opt-in extension manifest for F11; never auto-enable programs
    #[arg(long, value_name = "FILE", conflicts_with_all = ["init", "playground"])]
    extensions: Option<PathBuf>,
    /// Create a starter workspace without overwriting an existing file
    #[arg(long, conflicts_with = "check")]
    init: bool,
    /// Back up and upgrade an existing unversioned workspace in place, offline
    #[arg(long, conflicts_with_all = ["init", "check", "node", "extensions", "playground", "notify_updates"])]
    migrate_config: bool,
    /// Validate configuration and exit without contacting nodes
    #[arg(long)]
    check: bool,
    /// Compare with the latest stable GitHub release and exit without installing
    #[arg(long, exclusive = true)]
    check_update: bool,
    /// Check GitHub once in the background for this interactive session
    #[arg(long, conflicts_with_all = ["init", "check", "playground"])]
    notify_updates: bool,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Run without a terminal; emit JSON Lines in workspace order
    Run(automation::Options),
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<ExitCode> {
    let mut cli = Cli::parse();
    if let Some(Command::Run(options)) = cli.command.take() {
        return options.run(cli).await;
    }
    if cli.check_update {
        let summary = api::updates::check().await?;
        println!(
            "Installed v{}\n{summary}\nhttps://github.com/sourcenetwork/lazydefra/releases/latest",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(ExitCode::SUCCESS);
    }
    interactive(cli).await?;
    Ok(ExitCode::SUCCESS)
}

async fn interactive(cli: Cli) -> Result<()> {
    let implicit = cli.config.is_none();
    let path = match cli.config {
        Some(p) => p,
        None => config::default_path()?,
    };
    if cli.init {
        Workspace::init(&path)?;
        println!("Created {}", path.display());
        return Ok(());
    }
    if cli.migrate_config {
        match Workspace::migrate(path)? {
            Some(backup) => println!(
                "Migrated to workspace format 1. Original: {}",
                backup.display()
            ),
            None => println!("Already workspace format 1; unchanged."),
        }
        return Ok(());
    }
    let workspace = Workspace::load(
        path,
        implicit && (!cli.check || cli.playground.is_some() || cli.extensions.is_some()),
    )?;
    let (tx, rx) = mpsc::channel(256);
    let mut app = App::new(workspace, cli.node.as_deref(), tx)?;
    if let Some(path) = cli.extensions {
        match extensions::load(&path) {
            Ok(specs) => {
                if cli.check {
                    println!("Valid extension manifest: {} entries · v1", specs.len());
                    return Ok(());
                }
                app.extensions = app::extensions::Extensions::new(specs);
            }
            Err(error) if cli.check => return Err(error),
            Err(error) => {
                app.notice = "Extensions unavailable · F11 for details".into();
                app.extensions.error = Some(error.to_string());
            }
        }
    }
    if let Some(path) = cli.playground {
        let dialog = playground::Dialog::from_file(&path, &app.workspace.config.binary)?;
        if cli.check {
            println!("Valid scenario: {}", dialog.summary);
            return Ok(());
        }
        app.mode = app::Mode::Playground(Box::new(dialog));
    }
    if cli.check {
        println!(
            "Valid: {} ({} nodes)",
            app.workspace.path.display(),
            app.states.len()
        );
        return Ok(());
    }
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "interactive terminal required; try --help"
    );
    let mut terminal = ratatui::try_init()?;
    let result = run(&mut terminal, &mut app, rx, cli.notify_updates).await;
    if app.workspace.config.mouse {
        let _ = crossterm::execute!(io::stdout(), DisableMouseCapture);
    }
    let _ = crossterm::execute!(io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    app.shutdown().await;
    if let app::Mode::Playground(d) = &mut app.mode {
        d.shutdown().await?;
    }
    result
}

async fn run(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    mut rx: mpsc::Receiver<app::Message>,
    mut notify_updates: bool,
) -> Result<()> {
    crossterm::execute!(io::stdout(), EnableBracketedPaste)?;
    let mouse = app.workspace.config.mouse;
    if mouse {
        crossterm::execute!(io::stdout(), EnableMouseCapture)?;
    }
    let mut area = ratatui::layout::Rect::default();
    let mut events = EventStream::new();
    let mut refresh = time::interval(Duration::from_secs(app.workspace.config.refresh_seconds));
    refresh.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut clock = time::interval(Duration::from_secs(1));
    clock.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut frame = time::interval(Duration::from_millis(33));
    frame.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut dirty = true;
    let standalone = matches!(app.mode, app::Mode::Playground(_));
    if !standalone {
        app.refresh();
    }
    let terminate = termination();
    tokio::pin!(terminate);
    // Never poll the request without explicit consent. Drop it immediately on exit.
    let update = api::updates::check();
    tokio::pin!(update);
    if notify_updates {
        app.release = Some("Checking GitHub…".into());
    }
    loop {
        if standalone && !matches!(app.mode, app::Mode::Playground(_)) {
            break;
        }
        let monitoring = matches!(app.mode, app::Mode::Monitor(_));
        tokio::select! {
            result=playground::completed(&mut app.mode)=>result?,
            result=app.extensions.completed()=>app.extension_finished(result),
            result=&mut terminate=>{result?;break;}
            result = &mut update, if notify_updates => {
                notify_updates = false;
                app.release = Some(result.unwrap_or_else(|_| "Release check unavailable".into()));
            }
            _ = frame.tick(), if dirty => {
                area = terminal.draw(|f| ui::draw(f, app))?.area;
                dirty = false;
                continue;
            }
            _ = clock.tick(), if monitoring => (),
            _ = refresh.tick(), if !standalone => {
                if !app.monitoring_paused() {
                    app.probe();
                    app.sample_monitor(false);
                }
                app.refresh_map(false);
            },
            Some(msg) = rx.recv() => app.receive(msg),
            event = events.next() => match event.transpose()? {
                Some(Event::Key(k)) if k.kind == KeyEventKind::Press => if app.key(k) { break; },
                Some(Event::Paste(text)) => app.paste(&text),
                Some(Event::Mouse(event)) if mouse && matches!(event.kind,
                    crossterm::event::MouseEventKind::Down(_) | crossterm::event::MouseEventKind::ScrollUp | crossterm::event::MouseEventKind::ScrollDown
                ) => ui::mouse(app, area, event),
                Some(Event::Resize(..)) => area = ratatui::layout::Rect::default(),
                None => break,
                _ => continue,
            },
            _ = tokio::signal::ctrl_c() => break,
        }
        dirty = true;
    }
    Ok(())
}

async fn termination() -> io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        let mut hup = signal(SignalKind::hangup())?;
        tokio::select! {_=term.recv()=>(),_=hup.recv()=>()}
        Ok(())
    }
    #[cfg(not(unix))]
    std::future::pending().await
}
