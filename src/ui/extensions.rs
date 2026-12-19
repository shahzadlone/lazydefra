use super::*;
use crate::{app::extensions::Dialog, extensions::Kind};

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    let entries = &app.extensions.entries;
    match dialog {
        Dialog::Menu(_) if entries.is_empty() => {
            let inner = modal(f, area, "Extensions · F11 · Esc close", 10);
            let mut lines = Vec::new();
            if let Some(reason) = &app.extensions.error {
                lines.push(Line::from(reason.as_str()).fg(BAD));
            } else {
                lines.push("No extensions loaded".fg(WARN).into());
            }
            lines.extend([
                Line::default(),
                Line::from("Start with --extensions FILE to load a v1 manifest."),
                Line::from("Use --check to validate it without running programs."),
                Line::default(),
                Line::from("Built-in actions still work. See lazydefra(5).").fg(MUTED),
            ]);
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        Dialog::Menu(i) => {
            let [body, info, keys] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(3),
                Constraint::Length(1),
            ])
            .areas(area);
            f.render_widget(Clear, area);
            let rows = entries.iter().map(|entry| {
                let (label, color) = if app.node().readonly && entry.spec.kind == Kind::Command {
                    ("Blocked", WARN)
                } else if entry.enabled(app) {
                    ("Enabled", GOOD)
                } else if entry.failed {
                    ("Failed", BAD)
                } else {
                    ("Off", MUTED)
                };
                ListItem::new(Line::from(vec![
                    format!("{label:<10}").fg(color),
                    format!("{:<10}", entry.kind()).fg(ACCENT),
                    entry.spec.name.as_str().bold(),
                ]))
            });
            list(
                f,
                body,
                panel("Extensions · F11 · session only", true),
                rows,
                *i,
            );
            let entry = &entries[*i];
            let action = if app.node().readonly && entry.spec.kind == Kind::Command {
                "Read-only profile · commands disabled"
            } else if !entry.enabled(app) {
                "Review access before enabling · not sandboxed"
            } else if entry.spec.kind == Kind::Panel {
                "Open read-only panel · manual refresh"
            } else {
                "Review command and exact input · may write"
            };
            f.render_widget(
                Paragraph::new(vec![
                    field("Access", entry.access()),
                    field("Enter", action),
                    Line::default(),
                ]),
                info,
            );
            f.render_widget(
                " j/k Select  Enter Review/open  d Disable  Esc Close".fg(ACCENT),
                keys,
            );
        }
        Dialog::Review {
            text,
            input,
            scroll,
            ..
        } => {
            let (title, hint) = if input.is_some() {
                (
                    "Run extension command?",
                    " y Run once  n/Esc Back  j/k Scroll  h/l Pan  Home Reset",
                )
            } else {
                (
                    "Enable extension?",
                    " y Enable  n/Esc Back  j/k Scroll  h/l Pan  Home Reset",
                )
            };
            documents::report(f, area, title, text, *scroll, hint);
        }
        Dialog::Running(index) => {
            let inner = modal(f, area, "Running extension · 5s limit", 6);
            f.render_widget(
                Paragraph::new(vec![
                    Line::from(entries[*index].spec.name.as_str()).bold(),
                    Line::default(),
                    Line::from("Esc Cancel and disable · changes may remain").fg(WARN),
                ]),
                inner,
            );
        }
        Dialog::Output {
            index,
            text,
            scroll,
        } => {
            let entry = &entries[*index];
            let label = if entry.failed {
                "Disabled"
            } else if entry.spec.kind == Kind::Panel {
                "Read-only panel"
            } else {
                "Command output"
            };
            let title = format!("{} · {}", label, entry.spec.name);
            let hint = if !entry.failed && entry.spec.kind == Kind::Panel {
                " r Refresh  Esc Back  j/k Scroll  h/l Pan  Home Reset"
            } else {
                " Esc Back  j/k Scroll  h/l Pan  Home Reset"
            };
            documents::report(f, area, &title, text, *scroll, hint);
        }
    }
}
