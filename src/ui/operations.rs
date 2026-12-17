use super::*;
use crate::app::operations::{Dialog, Field};

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    match dialog {
        Dialog::Menu => {
            let inner = modal(f, area, "Identity & operations · Esc close", 16);
            let lines = vec![
                field("Node", app.node().name.as_str()),
                field("Endpoint", app.node().url.as_str()),
                field("CLI", app.state().cli_identity().fg(GOOD)),
                Line::from("HTTP views and GraphQL stay unsigned.".fg(WARN)),
                Line::default(),
                field("l / i", "List key names / enter or clear CLI alias"),
                field("n", "Node access control and public identity"),
                field("p", "Document policy bindings"),
                field("s", "Live storage statistics"),
                Line::default(),
                field("e", "Export documents to new JSON file"),
                field("r", "Review and restore a document backup"),
                Line::default(),
                Line::from(
                    format!(
                        "Use {} query '…' for signed GraphQL via the CLI.",
                        app.workspace.config.bindings.key(':')
                    )
                    .fg(MUTED),
                ),
            ];
            f.render_widget(Paragraph::new(lines), inner);
        }
        Dialog::Names(names, index) => {
            let inner = modal(
                f,
                area,
                "Key names · Enter selects a candidate · Esc back",
                16,
            );
            list(
                f,
                inner,
                panel(" CLI checks identity on use ", true),
                names.iter().map(|name| ListItem::new(name.as_str())),
                *index,
            );
        }
        Dialog::Input(field, input) => {
            let (title, hint) = match field {
                Field::Identity => (
                    "CLI identity name",
                    "Keyring alias only · empty resets · never paste keys",
                ),
                Field::Policy => (
                    "Policy bindings",
                    "Collection or policy ID · empty for all visible bindings",
                ),
                Field::Export => (
                    "Export documents",
                    "New absolute file path · plaintext JSON",
                ),
                Field::Restore => (
                    "Restore documents",
                    "Existing absolute JSON path · fresh target only",
                ),
            };
            let inner = modal(f, area, title, 6);
            f.render_widget(hint.fg(ACCENT), row(inner, 0));
            editor(f, row(inner, 1), input, true);
            f.render_widget("Enter Continue   Esc Cancel", row(inner, 3));
        }
        Dialog::Waiting => {
            modal(f, area, "Preparing… · Esc cancel", 4);
        }
        Dialog::Review { text, scroll, .. } => {
            let inner = modal(
                f,
                area,
                "Backup review · y submit / n edit · j/k scroll",
                18,
            );
            f.render_widget(
                Paragraph::new(text.as_str())
                    .wrap(Wrap { trim: false })
                    .scroll((*scroll, 0)),
                inner,
            );
        }
    }
}
