use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use tui_input::Input;
mod advanced;
mod batch;
mod documents;
mod extensions;
mod history;
mod lab;
mod monitor;
mod operations;
mod playground;
mod pointer;
mod preferences;
mod studio;
pub use pointer::mouse;
mod topology;
mod transfer;

use crate::app::{App, Confirm, Explorer, ExplorerMode, Listing, Mode, Panel, View, query::Dialog};

const ACCENT: Color = Color::LightCyan;
const MUTED: Color = Color::DarkGray;
const GOOD: Color = Color::LightGreen;
const WARN: Color = Color::Yellow;
const BAD: Color = Color::LightRed;

pub fn draw(f: &mut Frame, app: &App) {
    draw_workspace(f, app);
    preferences::apply(f, app.workspace.config.theme);
}

fn sections(area: Rect) -> [Rect; 3] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area)
}

fn panels(body: Rect) -> [Rect; 5] {
    let [left, right] = Layout::horizontal([
        Constraint::Length((body.width / 3).clamp(23, 40)),
        Constraint::Fill(1),
    ])
    .areas(body);
    let [nodes, collections, peers] = Layout::vertical([
        Constraint::Fill(3),
        Constraint::Fill(4),
        Constraint::Fill(3),
    ])
    .areas(left);
    let [detail, log] = Layout::vertical([Constraint::Fill(2), Constraint::Fill(1)]).areas(right);
    [nodes, collections, peers, detail, log]
}

fn draw_workspace(f: &mut Frame, app: &App) {
    let area = f.area();
    if area.width < 64 || area.height < 18 {
        f.render_widget(
            Paragraph::new("LazyDefra · resize to 64 × 18 or larger").fg(WARN),
            area,
        );
        return;
    }
    if let Mode::Playground(dialog) = &app.mode {
        playground::draw(f, area, dialog);
        return;
    }
    if let Mode::History(dialog) = &app.mode {
        history::draw(f, app, area, dialog);
        return;
    }
    if let Mode::Monitor(m) = &app.mode {
        monitor::draw(f, app, m, area);
        return;
    }
    if let Mode::Lab(crate::app::lab::Dialog::Map(map)) = &app.mode {
        topology::draw(f, app, map, area);
        return;
    }
    let [header, body, footer] = sections(area);
    let node = app.node();
    let state = app.state();
    let access = if node.readonly { " READ ONLY " } else { "" };
    let top = Line::from(vec![
        " LazyDefra ".black().bg(ACCENT).bold(),
        access.black().bg(WARN).bold(),
        format!("  {}  ", node.name).bold(),
        node.url.as_str().fg(ACCENT),
        state
            .identity
            .as_ref()
            .map(|s| format!("  CLI: {s}"))
            .unwrap_or_default()
            .fg(GOOD),
    ]);
    f.render_widget(top, header);
    let [nodes, collections, peers, detail, log] = panels(body);
    let rows = app
        .workspace
        .config
        .nodes
        .iter()
        .zip(&app.states)
        .map(|(n, s)| {
            let mark = match &s.health {
                Some(Ok(_)) => "● ".fg(GOOD),
                Some(Err(_)) => "× ".fg(BAD),
                None => "· ".fg(WARN),
            };
            let tag = if n.readonly {
                " RO"
            } else if s.running() {
                " PID"
            } else if n.rootdir.is_some() {
                " M"
            } else {
                ""
            };
            ListItem::new(Line::from(vec![
                mark,
                Span::raw(n.name.as_str()),
                tag.fg(WARN),
            ]))
        });
    list(
        f,
        nodes,
        panel("1 Nodes", app.panel == Panel::Nodes),
        rows,
        app.selected,
    );
    listing(
        f,
        collections,
        "2 Collections",
        &state.collections,
        app.panel == Panel::Collections,
        state.loading,
    );
    listing(
        f,
        peers,
        "3 Peers",
        &state.peers,
        app.panel == Panel::Peers,
        state.loading,
    );

    let overview = state.title.is_empty();
    let title = if overview {
        "Node overview"
    } else {
        &state.title
    };
    let block = panel(&format!("4 {title}"), app.panel == Panel::Detail);
    if !state.busy
        && let Some(ex) = &state.explorer
        && matches!(ex.view, View::Rows)
    {
        documents(f, detail, block, ex);
    } else if overview {
        let status = match &state.health {
            Some(Ok(s)) => format!("● Online  ·  {s}").fg(GOOD),
            Some(Err(e)) => format!("× Unavailable  ·  {e}").fg(BAD),
            None => "Checking health…".fg(WARN),
        };
        let mut lines = vec![
            Line::from(status),
            app.release
                .as_deref()
                .map(|text| Line::from(text.fg(ACCENT)))
                .unwrap_or_default(),
            field(
                "Process",
                if state.running() {
                    "Owned by LazyDefra"
                } else if node.rootdir.is_some() {
                    "Managed · s to start"
                } else {
                    "External"
                },
            ),
            field(
                "Access",
                if node.readonly {
                    "Read only"
                } else {
                    "Read / write"
                },
            ),
            field("CLI", &app.workspace.config.binary),
        ];
        if let Some(root) = &node.rootdir {
            lines.push(field("Data", root.display().to_string()));
        }
        lines.push(field("Config", app.workspace.path.display().to_string()));
        lines.push(Line::default());
        lines.push(Line::from(vec![
            format!(" {} ", app.workspace.config.bindings.key(':')).fg(ACCENT),
            "Client command   ".into(),
            format!("{} ", app.workspace.config.bindings.key('g')).fg(ACCENT),
            "GraphQL".into(),
        ]));
        f.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(block),
            detail,
        );
    } else {
        let (row, col) = state.scroll;
        let lines: Vec<_> = state
            .output
            .lines()
            .skip(row as usize)
            .take(detail.height as usize)
            .map(output_line)
            .collect();
        f.render_widget(Paragraph::new(lines).scroll((0, col)).block(block), detail);
    }
    let entries = state
        .activity
        .iter()
        .rev()
        .map(|line| ListItem::new(line.as_str()));
    let active = app.panel == Panel::Activity;
    let log_block = panel("5 Activity · newest first", active);
    if state.activity.is_empty() {
        f.render_widget(
            Paragraph::new("Waiting for activity…")
                .fg(MUTED)
                .block(log_block),
            log,
        );
    } else {
        list(f, log, log_block, entries, state.log_offset);
    }
    let bindings = &app.workspace.config.bindings;
    let peer_hint;
    let hints = match app.panel {
        Panel::Nodes => "a Add  d Remove  s Start/stop",
        Panel::Collections => "Enter Schema  v Documents  i Indexes",
        Panel::Peers => {
            peer_hint = format!("{} Replication lab  Enter Peer", bindings.key('P'));
            &peer_hint
        }
        Panel::Detail => "j/k Scroll  h/l Pan  Home Reset",
        Panel::Activity => "j/k Select  Enter Inspect",
    };
    let refresh = bindings.key('r');
    let hint = if !app.notice.is_empty() {
        app.notice.as_str().fg(WARN)
    } else if matches!(app.mode, Mode::Help) {
        app.release
            .as_deref()
            .unwrap_or(" --notify-updates checks GitHub once · off by default")
            .fg(ACCENT)
    } else if matches!(app.mode, Mode::Palette(_)) {
        " Type to filter  ↑/↓ Select  Enter Open  Esc Back".fg(ACCENT)
    } else if matches!(app.mode, Mode::Extensions(_)) {
        " External programs run as your user · trust the executable".fg(WARN)
    } else if matches!(app.mode, Mode::Advanced(_)) {
        if let Some(tx) = &state.advanced.transaction {
            tx.label().fg(WARN)
        } else if state.query.signed {
            " Signed GraphQL · analysis disabled".fg(WARN)
        } else {
            " Unsigned HTTP".fg(MUTED)
        }
    } else if matches!(
        app.mode,
        Mode::Lab(_)
            | Mode::Operations(_)
            | Mode::Batch(_)
            | Mode::Studio(_)
            | Mode::Documents(_)
            | Mode::Transfer(_)
    ) {
        " Esc Back  ·  Check the target before submitting".fg(ACCENT)
    } else if state.query.streaming() {
        " x Cancel and edit  1 Nodes  j/k Scroll  h/l Pan  q Quit".fg(WARN)
    } else if matches!(app.mode, Mode::Query(Dialog::Edit)) {
        " F12 Studio  Enter New line  Tab Complete  Ctrl-U Clear  Esc Back".fg(ACCENT)
    } else if matches!(app.mode, Mode::Query(_)) {
        " Esc Back to editor".fg(ACCENT)
    } else if state.advanced.transaction.is_some() {
        " F12 Transaction tracked · other tools run outside it".fg(WARN)
    } else if app.panel == Panel::Detail
        && let Some(ex) = &state.explorer
    {
        match ex.view {
            View::Rows => {
                format!(" F4 Studio  F6 History  F7 Transfer  Space Mark  / Search  n/p Page  Enter Open  m Heads  c Commits  i Indexes  {refresh} Reload  Esc Back").into()
            }
            View::Document(_) if node.readonly => {
                Span::raw(" F4 Studio  F6 History  Read only  c Commits  j/k Scroll  Esc Back")
            }
            View::Document(_) => " F4 Studio  F6 History  e JSON  c Commits  j/k Scroll  Esc Back".into(),
            View::Report => format!(" Esc Documents  j/k Scroll  h/l Pan  {refresh} Reload").into(),
        }
        .fg(ACCENT)
    } else {
        format!(
            " Ctrl-P Actions  ? Help  {} CLI  {} GraphQL  {hints}  {refresh} Refresh  q Quit",
            bindings.key(':'),
            bindings.key('g')
        )
        .fg(ACCENT)
    };
    f.render_widget(Line::from(hint), footer);
    overlay(f, app, body);
}

fn documents(f: &mut Frame, area: Rect, block: Block<'static>, ex: &Explorer) {
    let inner = block.inner(area);
    f.render_widget(block, area);
    let [filter, rows, selected] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    let pattern = if ex.search.is_empty() {
        "all documents"
    } else {
        &ex.search
    };
    f.render_widget(field("Search", pattern), filter);
    if ex.page.rows.is_empty() {
        f.render_widget("No results · / search again".fg(WARN), rows);
        return;
    }
    let items = ex.page.rows.iter().enumerate().map(|(index, doc)| {
        let mut parts = vec![format!("{:>3} ", ex.offset + index + 1).fg(MUTED)];
        if ex.marked[index] {
            parts.push("[x] ".fg(GOOD));
        }
        for (name, value) in doc
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| *k != "_docID")
        {
            parts.push(format!("{name}:").fg(ACCENT));
            parts.push(format!("{value}  ").into());
        }
        if parts.len() == 1 {
            parts.push(doc["_docID"].as_str().unwrap().into());
        }
        ListItem::new(Line::from(parts))
    });
    list(f, rows, Block::default(), items, ex.selected);
    f.render_widget(
        Line::from(vec![" ID ".fg(ACCENT), ex.id().unwrap().into()]),
        selected,
    );
}

fn field<'a>(label: &str, text: impl Into<Span<'a>>) -> Line<'a> {
    Line::from(vec![format!("{label:<10}").fg(ACCENT), text.into()])
}

// Highlight visible pretty-printed JSON fields without parsing or copying a response.
fn output_line(line: &str) -> Line<'_> {
    if line.starts_with("+ ") {
        return Line::from(line.fg(GOOD));
    }
    if line.starts_with("- ") {
        return Line::from(line.fg(BAD));
    }
    if line.trim_start().starts_with('"')
        && let Some((key, value)) = line.split_once("\": ")
    {
        let color = if value.starts_with('"') { GOOD } else { WARN };
        return Line::from(vec![
            key.fg(ACCENT),
            "\"".fg(ACCENT),
            ": ".into(),
            value.fg(color),
        ]);
    }
    Line::raw(line)
}

fn panel(title: &str, active: bool) -> Block<'static> {
    let color = if active { ACCENT } else { MUTED };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(color))
        .title(
            format!(" {title} ")
                .bold()
                .fg(if active { ACCENT } else { Color::Gray }),
        )
}

// One-line rows scroll just enough to keep the selection visible. Pointer
// hit-testing uses the same origin; avoid constructing offscreen list items.
fn first_row(area: Rect, index: usize) -> usize {
    (index + 1).saturating_sub(area.height.into())
}

fn list<'a>(
    f: &mut Frame,
    area: Rect,
    block: Block<'static>,
    rows: impl Iterator<Item = ListItem<'a>>,
    index: usize,
) {
    let inner = block.inner(area);
    if inner.is_empty() {
        f.render_widget(block, area);
        return;
    }
    let start = first_row(inner, index);
    let widget = List::new(rows.skip(start).take(inner.height.into()))
        .block(block)
        .highlight_symbol("▸ ")
        .highlight_style(Style::new().bg(Color::Rgb(35, 54, 71)).bold());
    f.render_stateful_widget(
        widget,
        area,
        &mut ListState::default().with_selected(Some(index - start)),
    );
}

fn listing(f: &mut Frame, area: Rect, title: &str, data: &Listing, active: bool, loading: bool) {
    let block = panel(title, active);
    if data.items.is_empty() {
        let label = if loading {
            "Loading…".fg(WARN)
        } else if data.disabled {
            "P2P disabled".fg(MUTED)
        } else if data.error.is_some() {
            "Unavailable · Enter".fg(BAD)
        } else {
            "None".fg(MUTED)
        };
        f.render_widget(Paragraph::new(Line::from(label)).block(block), area);
    } else {
        list(
            f,
            area,
            block,
            data.items
                .iter()
                .map(|item| ListItem::new(item.name.as_str())),
            data.index,
        );
    }
}

fn modal_rect(area: Rect, height: u16) -> Rect {
    let w = area.width.min(80) - 2;
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

fn modal(f: &mut Frame, area: Rect, title: &str, height: u16) -> Rect {
    let rect = modal_rect(area, height);
    let block = panel(title, true);
    let inner = block.inner(rect);
    f.render_widget(Clear, rect);
    f.render_widget(block, rect);
    inner.inner(Margin::new(1, 0))
}

fn row(area: Rect, n: u16) -> Rect {
    Rect::new(area.x, area.y + n, area.width, 1)
}

fn editor(f: &mut Frame, area: Rect, input: &Input, active: bool) {
    let offset = input.visual_scroll(usize::from(area.width - 1));
    let p = Paragraph::new(input.value()).scroll((0, offset as u16));
    f.render_widget(
        if active {
            p.bg(Color::Rgb(35, 54, 71))
        } else {
            p
        },
        area,
    );
    if active {
        f.set_cursor_position((
            area.x + input.visual_cursor().saturating_sub(offset) as u16,
            area.y,
        ));
    }
}

fn query_workspace(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    let q = &app.state().query;
    f.render_widget(Clear, area);
    let [body, keys] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    match dialog {
        Dialog::Edit => {
            let [operation, variables] = Layout::vertical([
                Constraint::Fill(if q.editing_variables { 1 } else { 2 }),
                Constraint::Fill(if q.editing_variables { 2 } else { 1 }),
            ])
            .areas(body);
            for (rect, buffer, label, active) in [
                (
                    operation,
                    &q.operation,
                    if let Some(tx) = &app.state().advanced.transaction {
                        format!("F12 → r · {}", tx.label())
                    } else if q.signed {
                        format!(
                            "GraphQL · Signed CLI: {} · {}",
                            app.state().identity.as_deref().unwrap_or("alias required"),
                            q.schema_status
                        )
                    } else {
                        format!("GraphQL · Unsigned HTTP · {}", q.schema_status)
                    },
                    !q.editing_variables,
                ),
                (
                    variables,
                    &q.variables,
                    "Variables · JSON object".into(),
                    q.editing_variables,
                ),
            ] {
                let block = panel(&label, active);
                let inner = block.inner(rect);
                f.render_widget(block, rect);
                buffer.draw(f, inner, active);
            }
            f.render_widget(
                if app.state().advanced.transaction.is_some() {
                    " F2 Vars F3 Open F4 Save F7 History F12 Transaction"
                } else {
                    " F2 Vars F3 Open F4 Save F5 Run F6 Plan F7 History F8 Signing"
                }
                .fg(ACCENT),
                keys,
            );
        }
        Dialog::Review {
            kind, text, scroll, ..
        } => {
            let title = match kind {
                crate::api::query::Kind::Run => "Review GraphQL · may change data",
                crate::api::query::Kind::Explain => "Review explain plan request",
                crate::api::query::Kind::Subscribe => "Review live subscription",
            };
            let block = panel(title, true);
            let inner = block.inner(body);
            f.render_widget(block, body);
            let lines = text
                .lines()
                .skip(scroll.0)
                .take(inner.height.into())
                .map(output_line)
                .collect::<Vec<_>>();
            f.render_widget(Paragraph::new(lines).scroll((0, scroll.1)), inner);
            f.render_widget(
                " y Submit once  n/Esc Edit  j/k Scroll  h/l Pan  Home Reset".fg(WARN),
                keys,
            );
        }
        Dialog::Save(name) => {
            let inner = modal(f, area, "Save query · Enter save / Esc back", 6);
            f.render_widget(
                "Name · shared across this workspace".fg(ACCENT),
                row(inner, 0),
            );
            editor(f, row(inner, 1), name, true);
            f.render_widget(
                "Saves query and variables as plain text. No secrets.".fg(WARN),
                row(inner, 3),
            );
        }
        Dialog::Replace(_, name) => {
            let inner = modal(f, area, "Replace saved query? · y replace / n back", 6);
            f.render_widget(
                Paragraph::new(name.as_str()).wrap(Wrap { trim: false }),
                inner,
            );
        }
        Dialog::Open(library, index) => list(
            f,
            body,
            panel("Saved queries · workspace", true),
            library
                .entries
                .keys()
                .map(|name| ListItem::new(name.as_str())),
            *index,
        ),
        Dialog::History(index) => list(
            f,
            body,
            panel("GraphQL history · newest first", true),
            q.history
                .iter()
                .map(|draft| ListItem::new(draft.query.trim().lines().next().unwrap_or_default())),
            *index,
        ),
    }
    if matches!(dialog, Dialog::Open(..) | Dialog::History(_)) {
        f.render_widget(
            " j/k Select  Enter Replace current draft  Esc Back".fg(ACCENT),
            keys,
        );
    }
}

fn overlay(f: &mut Frame, app: &App, area: Rect) {
    match &app.mode {
        Mode::Browse | Mode::Monitor(_) | Mode::History(_) | Mode::Playground(_) => (),
        Mode::Palette(palette) => preferences::palette(f, app, area, palette),
        Mode::Query(dialog) => query_workspace(f, app, area, dialog),
        Mode::Advanced(dialog) => advanced::draw(f, app, area, dialog),
        Mode::Transfer(dialog) => transfer::draw(f, app, area, dialog),
        Mode::Extensions(dialog) => extensions::draw(f, app, area, dialog),
        Mode::Studio(dialog) => studio::draw(f, app, area, dialog),
        Mode::Documents(dialog) => documents::draw(f, app, area, dialog),
        Mode::Batch(dialog) => batch::draw(f, app, area, dialog),
        Mode::Lab(dialog) => lab::draw(f, app, area, dialog),
        Mode::Operations(dialog) => operations::draw(f, app, area, dialog),
        Mode::Help => {
            let inner = modal(f, area, "LazyDefra · any key to close", 17);
            let key = |c| app.workspace.config.bindings.key(c);
            let help = [
                ("Ctrl-P F8 F9", "Actions / Monitor / Schema Studio"),
                ("F10 F11 F12", "Playground / Extensions / Query Studio"),
                ("1–5 / Tab", "Focus a panel · Shift-Tab goes back"),
                ("j/k  ↑/↓", "Select or scroll · PgUp/PgDn move 10"),
                (
                    &key('I').to_string(),
                    "Security Studio, CLI identity and backups",
                ),
                ("Enter", "Inspect selected item · Esc to nodes"),
                (
                    "a / d / s",
                    "Add (F2 read-only), remove or start/stop a node",
                ),
                ("v i / n p", "Browse, indexes, search, next/previous"),
                (
                    "F4 F6 F7",
                    "Document Studio / Time Travel / Import & export",
                ),
                ("Enter c e", "Open row · commits · JSON patch"),
                (&key(':').to_string(), "Run a DefraDB client command"),
                (
                    &format!("{} / x", key('g')),
                    "GraphQL workspace / cancel subscription",
                ),
                (
                    &format!("{} / q", key('r')),
                    "Refresh / quit and stop managed children",
                ),
                (
                    &format!("{} / m", key('P')),
                    "Replication map, timeline / compare heads",
                ),
                (
                    &key('W').to_string(),
                    "Workspace groups, actions and results",
                ),
            ];
            f.render_widget(
                Paragraph::new(
                    help.into_iter()
                        .map(|(k, v)| field(k, v))
                        .collect::<Vec<_>>(),
                ),
                inner,
            );
        }
        Mode::Explorer(ExplorerMode::Search(input) | ExplorerMode::Patch(input)) => {
            let (title, example) = if matches!(app.mode, Mode::Explorer(ExplorerMode::Search(_))) {
                (
                    "Search · Enter to apply",
                    "Text or document ID · % wildcard · empty clears",
                )
            } else {
                (
                    "Patch · Enter to review",
                    r#"JSON object, e.g. {"title":"Dune"} · Esc cancels"#,
                )
            };
            let inner = modal(f, area, title, 5);
            f.render_widget(example.fg(ACCENT), row(inner, 0));
            editor(f, row(inner, 2), input, true);
        }
        Mode::Explorer(ExplorerMode::Review {
            preview, scroll, ..
        }) => {
            let inner = modal(f, area, "Review patch · y apply / n cancel / Esc edit", 18);
            let [text, keys] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
            let lines = preview
                .lines()
                .skip(scroll.0.into())
                .take(text.height.into())
                .map(output_line)
                .collect::<Vec<_>>();
            f.render_widget(Paragraph::new(lines).scroll((0, scroll.1)), text);
            f.render_widget("j/k Scroll · h/l Pan · Home Reset".fg(ACCENT), keys);
        }
        Mode::Add {
            fields,
            index,
            readonly,
        } => {
            let inner = modal(f, area, "Add node", 10);
            for (i, label) in [
                "Name",
                "HTTP(S) URL",
                "Root directory (optional · enables local management)",
            ]
            .iter()
            .enumerate()
            {
                f.render_widget((*label).fg(ACCENT), row(inner, i as u16 * 2));
                editor(f, row(inner, i as u16 * 2 + 1), &fields[i], i == *index);
            }
            f.render_widget(
                format!("F2  Read only: {}", if *readonly { "yes" } else { "no" }).fg(WARN),
                row(inner, 6),
            );
            f.render_widget(
                "Tab  Next field    Enter  Save    Esc  Cancel",
                row(inner, 7),
            );
        }
        Mode::Command(input, _) => {
            let inner = modal(f, area, "DefraDB client · e.g. collection list", 6);
            f.render_widget(app.node().url.as_str().fg(ACCENT), row(inner, 0));
            editor(f, row(inner, 1), input, true);
            f.render_widget("↑/↓ History    Enter Review    Esc Cancel", row(inner, 3));
        }
        Mode::Confirm(action) => {
            let inner = modal(f, area, "Confirm · y yes / n cancel", 10);
            let message = match action {
                Confirm::Remove => "Forget this profile? No data files will be removed.",
                Confirm::Stop => "Stop the process LazyDefra started?",
                Confirm::Quit => {
                    "Quit and stop all owned nodes? Pending requests may still commit. Transaction tracking will be lost; no automatic discard."
                }
                Confirm::Execute { args, scroll, .. } => {
                    let identity = args
                        .iter()
                        .enumerate()
                        .find_map(|(i, a)| {
                            a.strip_prefix("--identity-name=")
                                .or_else(|| (a == "--identity-name").then(|| args[i + 1].as_str()))
                        })
                        .unwrap_or("CLI default");
                    let command = shell_words::join(
                        std::iter::once(&app.workspace.config.binary).chain(args),
                    );
                    let text = format!(
                        "{} · {}\nIdentity: {identity}\nRun CLI? This may change data. Esc edit · j/k scroll\n\n{command}",
                        app.node().name,
                        app.node().url
                    );
                    f.render_widget(
                        Paragraph::new(text)
                            .wrap(Wrap { trim: false })
                            .scroll((*scroll, 0)),
                        inner,
                    );
                    return;
                }
            };
            let node = app.node();
            f.render_widget(
                Paragraph::new(format!("{}  ·  {}\n\n{message}", node.name, node.url))
                    .wrap(Wrap { trim: false }),
                inner,
            );
        }
    }
}
