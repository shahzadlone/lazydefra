use super::*;
use crate::app::lab::Dialog;

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    match dialog {
        Dialog::Map(_) => unreachable!("topology uses the full terminal"),
        Dialog::Menu => {
            let inner = modal(f, area, "Replication lab", 16);
            let hub = if app.workspace.config.hub.is_none() {
                "Not configured"
            } else if app.hub.status.is_empty() {
                "Stopped"
            } else {
                &app.hub.status
            };
            let lines = [
                field("Target", app.node().name.as_str()),
                field(
                    "Hub",
                    hub.fg(if app.hub.address.is_some() {
                        GOOD
                    } else {
                        WARN
                    }),
                ),
                Line::default(),
                field("t / i", "Topology + timeline / node replication status"),
                field("m", "Compare 1–10 document heads across profiles"),
                field("h", "Start / stop local pinc hub"),
                Line::default(),
                field("c / d", "Connect / disconnect peer"),
                field("s / u", "Subscribe / unsubscribe collection"),
                field("+ / -", "Subscribe / unsubscribe document"),
                field("y", "Sync one document from peers"),
                field("a / r", "Add / remove collection replicator"),
                Line::default(),
                Line::from("Use @profile or paste a P2P address.".fg(MUTED)),
            ];
            f.render_widget(Paragraph::new(Vec::from(lines)), inner);
        }
        Dialog::Hub(start) => {
            let config = app.workspace.config.hub.as_ref().unwrap();
            let inner = modal(f, area, "Workspace hub · y confirm / n cancel", 12);
            let action = if *start {
                "Start an open loopback hub? Any local peer can join."
            } else {
                "Stop this hub? Attached nodes may lose topic delivery."
            };
            let text = format!(
                "{action}\n\nUDP 127.0.0.1:{}\nRoot {}\nCLI {}",
                config.port,
                config.rootdir.display(),
                app.workspace.config.binary
            );
            f.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), inner);
        }
        Dialog::Form(form) | Dialog::Resolving(form) => {
            let inner = modal(f, area, form.task.title(), 10);
            let resolving = matches!(dialog, Dialog::Resolving(_));
            let mut y = 0;
            if let Some(label) = form.task.target() {
                f.render_widget(label.fg(ACCENT), row(inner, y));
                editor(
                    f,
                    row(inner, y + 1),
                    &form.target,
                    !resolving && !form.second,
                );
                y += 3;
            }
            if form.task.collection() {
                f.render_widget("Collection name".fg(ACCENT), row(inner, y));
                editor(
                    f,
                    row(inner, y + 1),
                    &form.collection,
                    !resolving && (form.second || y == 0),
                );
            }
            let hint = if resolving {
                "Resolving peer address…  Esc Back"
            } else {
                "Tab Next field  Enter Review  Esc Cancel"
            };
            f.render_widget(hint.fg(ACCENT), row(inner, 7));
        }
        Dialog::Review { text, scroll, .. } => {
            let inner = modal(f, area, "Review · y submit / n edit · j/k scroll", 18);
            f.render_widget(
                Paragraph::new(text.as_str())
                    .wrap(Wrap { trim: false })
                    .scroll((*scroll, 0)),
                inner,
            );
        }
    }
}
