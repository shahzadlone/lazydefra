use super::*;
use crate::app::operations::{Dialog, Field};

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    match dialog {
        Dialog::Menu => {
            let inner = modal(
                f,
                area,
                "Security Studio · Identity & operations · Esc close",
                16,
            );
            let lines = vec![
                field("Node", app.node().name.as_str()),
                field("Endpoint", app.node().url.as_str()),
                field("CLI", app.state().cli_identity().fg(GOOD)),
                field("l / i", "List key names / enter or clear CLI alias"),
                field("m", "Permission matrix · compare signed reads"),
                field("x", "Encryption · settings, indexes and access"),
                field("n", "Node access control and public identity"),
                field("p / a", "Policy bindings / add document policy"),
                field("+ / -", "Grant / revoke a document relationship"),
                field("s", "Live storage statistics"),
                field("e", "Export a new backup · JSON or CAR"),
                field("r", "Review and restore a backup"),
                Line::default(),
                Line::from(
                    format!(
                        "{} then F8 toggles signing for GraphQL and new transactions",
                        app.workspace.config.bindings.key('g')
                    )
                    .fg(WARN),
                ),
            ];
            f.render_widget(Paragraph::new(lines), inner);
        }
        Dialog::Security(form) => {
            if let Some(review) = &form.review {
                super::documents::report(
                    f,
                    area,
                    form.action.title(),
                    &review.text,
                    review.scroll,
                    " y Submit  n/Esc Edit  j/k Scroll  h/l Pan  Home Reset",
                );
                return;
            }
            let [body, hint, keys] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(2),
                Constraint::Length(1),
            ])
            .areas(area);
            let block = panel(form.action.title(), true);
            let inner = block.inner(body);
            f.render_widget(Clear, area);
            f.render_widget(block, body);
            form.editor.draw(f, inner, true);
            f.render_widget(Paragraph::new(form.action.hint()).fg(MUTED), hint);
            f.render_widget(
                " F5 Review  Enter New line  Ctrl-U Clear  Esc Discard".fg(ACCENT),
                keys,
            );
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
                    "Export backup",
                    "New absolute path · JSON or CAR · not encrypted",
                ),
                Field::Restore => (
                    "Restore backup",
                    "Plain JSON or full CAR · absolute path · fresh target only",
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
