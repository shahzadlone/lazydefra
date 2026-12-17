mod api;
mod app;
mod config;
mod editor;
mod library;
mod process;
mod ui;

use std::{
    io::{self, IsTerminal},
    path::PathBuf,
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
    /// Use a specific TOML workspace
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Select a node by name at startup
    #[arg(short, long, conflicts_with = "init")]
    node: Option<String>,
    /// Create a starter workspace without overwriting an existing file
    #[arg(long, conflicts_with = "check")]
    init: bool,
    /// Validate configuration and exit without contacting nodes
    #[arg(long)]
    check: bool,
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let cli = Cli::parse();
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
    let workspace = Workspace::load(path, implicit && !cli.check)?;
    let (tx, rx) = mpsc::channel(256);
    let mut app = App::new(workspace, cli.node.as_deref(), tx)?;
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
    let result = run(&mut terminal, &mut app, rx).await;
    if app.workspace.config.mouse {
        let _ = crossterm::execute!(io::stdout(), DisableMouseCapture);
    }
    let _ = crossterm::execute!(io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    app.shutdown().await;
    result
}

async fn run(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    mut rx: mpsc::Receiver<app::Message>,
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
    app.refresh();
    loop {
        tokio::select! {
            _ = frame.tick(), if dirty => {
                area = terminal.draw(|f| ui::draw(f, app))?.area;
                dirty = false;
                continue;
            }
            _ = clock.tick(), if matches!(app.mode, app::Mode::Monitor(_)) => (),
            _ = refresh.tick() => {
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
