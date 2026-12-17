use super::*;
use crate::app::monitor::{Monitor, Page};
use std::time::Instant;

fn age(at: Instant, interval: u64) -> String {
    let elapsed = at.elapsed().as_secs();
    format!(
        "{elapsed}s ago{}",
        if elapsed > interval * 2 {
            " · stale"
        } else {
            ""
        }
    )
}

pub(super) fn draw(f: &mut Frame, app: &App, m: &Monitor, area: Rect) {
    let [header, body, hint, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let state = &app.states[m.focus];
    let node = &app.workspace.config.nodes[m.focus];
    let mut title = vec![" MONITOR ".black().bg(ACCENT).bold()];
    if m.paused {
        title.push(" Paused ".black().bg(WARN));
    }
    title.push(format!(" {}  ", node.name).bold());
    title.push(node.url.as_str().fg(ACCENT));
    f.render_widget(Line::from(title), header);
    let (keys, help) = match &m.page {
        Page::Summary => {
            summary(f, app, m, body);
            (
                " ↑/↓ Profile  a Activity  / Filter  c Capabilities  d Report",
                " p Pause/resume  r Sample now  Esc Back  ·  ? = unavailable",
            )
        }
        Page::Activity | Page::Filter => {
            let block = panel(" Activity · newest first · case-sensitive filter ", true);
            let inner = block.inner(body);
            f.render_widget(block, body);
            let [search, rows] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inner);
            let [prompt, input] =
                Layout::horizontal([Constraint::Length(2), Constraint::Fill(1)]).areas(search);
            f.render_widget("/ ".fg(ACCENT), prompt);
            let editing = matches!(m.page, Page::Filter);
            editor(f, input, &m.filter, editing);
            let logs = state
                .activity
                .iter()
                .rev()
                .filter(|line| line.contains(m.filter.value()))
                .map(|line| Line::from(line.as_str()));
            display(f, rows, logs, m.scroll);
            if editing {
                (
                    " Type to filter  Ctrl-U Clear  Enter or Esc Finish",
                    " Local display only · logs are never in the report",
                )
            } else {
                (
                    " / Filter  j/k Scroll  h/l Pan  Home Reset  Esc Back",
                    " Last 300 activity entries · includes managed child logs",
                )
            }
        }
        Page::Checks => {
            let block = panel(" Capabilities · unsigned HTTP and local CLI help ", true);
            let inner = block.inner(body);
            f.render_widget(block, body);
            if let Some((_, rows)) = &m.checks {
                display(
                    f,
                    inner,
                    rows.iter().map(|&(label, outcome)| {
                        Line::from(vec![format!("{label:<28} ").fg(ACCENT), outcome.into()])
                    }),
                    m.scroll,
                );
            } else {
                f.render_widget("Checking supported operations…".fg(WARN), inner);
            }
            (
                " j/k Scroll  h/l Pan  Home Reset  Esc Back",
                " Listed does not imply permission or successful execution",
            )
        }
        Page::Preview { file, text } => {
            let block = panel(" Diagnostics · focused profile only ", true);
            let inner = block.inner(body);
            f.render_widget(block, body);
            let lines =
                std::iter::once(Line::from(format!("Save to: {}", file.display()).fg(WARN)))
                    .chain(text.lines().map(output_line));
            display(f, inner, lines, m.scroll);
            (
                " y Save JSON  Esc Cancel  j/k Scroll  h/l Pan  Home Reset",
                " New file only · path and profile header are not exported",
            )
        }
    };
    f.render_widget(keys.fg(ACCENT), hint);
    if app.notice.is_empty() {
        f.render_widget(help.fg(MUTED), status);
    } else {
        f.render_widget(app.notice.as_str().fg(WARN), status);
    }
}

fn display<'a>(
    f: &mut Frame,
    area: Rect,
    lines: impl Iterator<Item = Line<'a>>,
    scroll: (usize, u16),
) {
    let lines = lines
        .skip(scroll.0)
        .take(area.height.into())
        .collect::<Vec<_>>();
    if lines.is_empty() {
        f.render_widget(
            if scroll.0 == 0 {
                "No matching entries"
            } else {
                "End · Home to reset"
            }
            .fg(WARN),
            area,
        );
    } else {
        f.render_widget(Paragraph::new(lines).scroll((0, scroll.1)), area);
    }
}

fn summary(f: &mut Frame, app: &App, m: &Monitor, area: Rect) {
    let config = &app.workspace.config;
    let interval = config.refresh_seconds;
    let [nodes, detail] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(9)]).areas(area);
    let profiles = config.nodes.iter().zip(&app.states).map(|(node, s)| {
        let (flag, latency, elapsed) = match s.probes.back() {
            Some(p) => {
                let (flag, time) = match p.latency_ms {
                    Some(ms) => ("Online ".fg(GOOD), format!("{ms}ms")),
                    None => ("Offline".fg(BAD), "—".into()),
                };
                (flag, time, age(p.at, interval))
            }
            None => ("No data".fg(WARN), "—".into(), String::new()),
        };
        ListItem::new(Line::from(vec![
            flag,
            format!(" {latency:>7}  {elapsed:<17} ").fg(MUTED),
            node.name.as_str().bold(),
        ]))
    });
    list(
        f,
        nodes,
        panel("Health + version · latency · last probe · profile", true),
        profiles,
        m.focus,
    );
    let state = &app.states[m.focus];
    let history = state
        .probes
        .iter()
        .map(|p| if p.latency_ms.is_some() { '+' } else { 'x' })
        .collect::<String>();
    let mut lines = vec![Line::from(vec![
        " Probes  ".fg(ACCENT),
        history.into(),
        "  + OK  x Lost  → newest".fg(MUTED),
    ])];
    if let Some(r) = &m.reading {
        let counters = &r.counters;
        let count = |n: Option<u64>| n.map_or_else(|| "?".to_owned(), |n| n.to_string());
        lines.push(
            format!(
                " /p2p/sync/status · {}{}",
                age(r.at, interval),
                if m.loading() { " · reading…" } else { "" }
            )
            .fg(ACCENT)
            .into(),
        );
        lines.push(
            format!(
                " Pending DAGs {}   Push active {}   Queued {}",
                count(counters.pending_dags),
                count(counters.active_jobs),
                count(counters.queued_items)
            )
            .into(),
        );
        lines.push(format!(" Push failures (total) {}", count(counters.failed_total)).into());
        lines.push(match r.process {
            Some(p) => format!(
                " Linux child · RSS {} KiB · CPU {} ms total",
                p.rss_kib, p.cpu_ms
            )
            .into(),
            None => " Child RSS / CPU unavailable".fg(MUTED).into(),
        });
    } else {
        lines.push(
            if m.loading() {
                " Reading sync and child metrics…"
            } else {
                " No sample · press r"
            }
            .fg(WARN)
            .into(),
        );
    }
    if let Some((at, _)) = &m.checks {
        lines.push(
            format!(
                " Capability results · {} · included in report",
                age(*at, interval)
            )
            .fg(MUTED)
            .into(),
        );
    }
    f.render_widget(
        Paragraph::new(lines).block(panel(" Observations · not proof of delivery ", false)),
        detail,
    );
}
