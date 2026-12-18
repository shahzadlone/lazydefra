use super::*;
use crate::app::batch::{Dialog, Outcome};

fn report(f: &mut Frame, area: Rect, text: &str, scroll: (usize, u16)) {
    let lines = text
        .lines()
        .skip(scroll.0)
        .take(area.height.into())
        .map(output_line)
        .collect::<Vec<_>>();
    f.render_widget(Paragraph::new(lines).scroll((0, scroll.1)), area);
}

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    let cfg = &app.workspace.config;
    match dialog {
        Dialog::Select(s) => {
            let inner = modal(
                f,
                area,
                "Workspace · Tab group · Space toggle · a all / n none",
                22,
            );
            let [group, nodes, keys, more] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Fill(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .areas(inner);
            let name = s
                .group
                .checked_sub(1)
                .and_then(|i| cfg.groups.keys().nth(i))
                .map(String::as_str)
                .unwrap_or("custom");
            f.render_widget(
                format!(
                    "Selection: {name} · {} marked",
                    s.marked.iter().filter(|m| **m).count()
                )
                .fg(ACCENT),
                group,
            );
            let items =
                cfg.nodes
                    .iter()
                    .zip(&app.states)
                    .zip(&s.marked)
                    .map(|((node, state), marked)| {
                        let mark = if *marked { "[x] " } else { "[ ] " };
                        let status = if state.busy {
                            "BUSY "
                        } else if node.readonly {
                            "RO "
                        } else {
                            ""
                        };
                        ListItem::new(Line::from(vec![
                            mark.fg(if *marked { GOOD } else { MUTED }),
                            status.fg(WARN),
                            node.name.as_str().bold(),
                            format!("  {}", node.url).fg(MUTED),
                        ]))
                    });
            list(f, nodes, panel(" j/k Select ", true), items, s.index);
            f.render_widget(
                "c Compare collections   : CLI   g Current GraphQL draft".fg(ACCENT),
                keys,
            );
            f.render_widget(
                "b Results   Esc Close   CLI: lazydefra run --help".fg(MUTED),
                more,
            );
        }
        Dialog::Command(_, input) => {
            let inner = modal(f, area, "Workspace CLI · selected profiles", 6);
            f.render_widget(
                "Uses each profile's CLI alias. No shell.".fg(ACCENT),
                row(inner, 0),
            );
            editor(f, row(inner, 1), input, true);
            f.render_widget("Enter Review   Esc Selection", row(inner, 3));
        }
        Dialog::Review { plan, scroll, .. } => {
            let inner = modal(
                f,
                area,
                "Review targets · y run / n edit · j/k scroll · h/l pan",
                24,
            );
            report(f, inner, &plan.text, *scroll);
        }
        Dialog::Results {
            index,
            detail,
            scroll,
        } => {
            let rows = &app.batch.rows;
            if *detail {
                let row = &rows[*index];
                let inner = modal(f, area, "Result · j/k scroll · h/l pan · Esc list", 24);
                let [header, body] =
                    Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).areas(inner);
                f.render_widget(
                    Paragraph::new(row.label.as_str())
                        .wrap(Wrap { trim: false })
                        .fg(ACCENT),
                    header,
                );
                let text = match &row.outcome {
                    Outcome::Skipped(reason) => reason,
                    Outcome::Done(text) if text.is_empty() => "Success · no stdout",
                    Outcome::Done(text) | Outcome::Failed(text) => text,
                    Outcome::Pending => "Pending…",
                };
                report(f, body, text, *scroll);
                return;
            }
            let reference = app.batch.reference();
            let items = rows.iter().enumerate().map(|(i, r)| {
                let status = match &r.outcome {
                    Outcome::Skipped(reason) => format!("Skip: {reason}").fg(MUTED),
                    Outcome::Pending => "Pending".fg(WARN),
                    Outcome::Failed(_) => "Error".fg(BAD),
                    Outcome::Done(text) => match reference {
                        Some((first, _)) if first == i => "Reference".fg(ACCENT),
                        Some((_, value)) if text == value => "Match".fg(GOOD),
                        _ => "Different".fg(WARN),
                    },
                };
                ListItem::new(Line::from(vec![
                    status,
                    "  ".into(),
                    r.label.as_str().into(),
                ]))
            });
            let inner = modal(
                f,
                area,
                "Workspace results · j/k select · Enter inspect · Esc close",
                22,
            );
            list(
                f,
                inner,
                panel(" Compared with first successful output ", true),
                items,
                *index,
            );
        }
    }
}
