use super::*;
use crate::playground::{Dialog, Phase};

pub(super) fn draw(f: &mut Frame, area: Rect, d: &Dialog) {
    let [header, summary, steps, status, body, keys, hint] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    f.render_widget(
        Line::from(vec![
            " NETWORK PLAYGROUND ".black().bg(ACCENT).bold(),
            "  Disposable · loopback only".fg(WARN),
        ]),
        header,
    );
    f.render_widget(d.summary.as_str().bold(), summary);
    let done = match d.phase() {
        None => 0,
        Some(Phase::Ready) => 1,
        Some(Phase::Isolated) => 2,
        Some(Phase::Diverged) => 3,
        Some(Phase::Merged) => 4,
    };
    let stages = [" s Seed ", " p Partition ", " w Fork ", " c Reconnect "];
    f.render_widget(
        Line::from(
            stages
                .into_iter()
                .enumerate()
                .map(|(i, s)| {
                    if i < done {
                        s.fg(GOOD)
                    } else if i == done && !d.busy() {
                        s.black().bg(ACCENT)
                    } else {
                        s.fg(MUTED)
                    }
                })
                .collect::<Vec<_>>(),
        ),
        steps,
    );
    let message = if d.status.is_empty() {
        "Review the scenario before starting"
    } else {
        &d.status
    };
    f.render_widget(
        message.fg(if d.failed {
            BAD
        } else if d.busy() {
            WARN
        } else {
            GOOD
        }),
        status,
    );
    let title = d.prompt().unwrap_or(if d.failed {
        "Experiment details"
    } else if done == 0 {
        "Scenario"
    } else {
        "Observed heads · snapshot"
    });
    let lines = d
        .report
        .lines()
        .skip(d.scroll.0)
        .take(body.height.into())
        .map(output_line)
        .collect::<Vec<_>>();
    f.render_widget(
        Paragraph::new(lines)
            .block(panel(title, true))
            .scroll((0, d.scroll.1)),
        body,
    );
    let controls = if d.busy() {
        " Working · Esc interrupts an experiment, not export/removal"
    } else if d.reviewing() {
        " y Confirm once    n / Esc Cancel"
    } else if done == 0 {
        if d.builtin {
            " s Start  a Replay  t Topology  e Export  Esc Back"
        } else {
            " s Start  a Replay all  e Export  Esc Exit"
        }
    } else {
        match d.phase().unwrap() {
            Phase::Ready => " p Partition   r Reset   d Remove   e Export",
            Phase::Isolated => " w Fork   r Reset   d Remove   e Export",
            Phase::Diverged => " c Reconnect   r Reset   d Remove   e Export",
            Phase::Merged => " r Reset   d Remove   e Export",
        }
    };
    f.render_widget(controls.fg(ACCENT), keys);
    f.render_widget(" j/k Scroll   h/l Pan   Home Reset view".fg(MUTED), hint);
}
