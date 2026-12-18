use super::*;
use crate::{api::transfer::Kind, app::transfer::Dialog};

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    match dialog {
        Dialog::Menu => {
            let inner = modal(f, area, "Import and export · F7", 15);
            let lines = vec![
                field("Profile", app.node().name.as_str()),
                field("Endpoint", app.node().url.as_str()),
                Line::default(),
                "Flat files · .csv or .json".fg(ACCENT).bold().into(),
                field("e", "Export all visible rows in a collection"),
                field("g", "Generate a seeded fixture file"),
                field("i", "Import with optional field mapping"),
                Line::default(),
                "Selection · .json with stored dependencies"
                    .fg(ACCENT)
                    .bold()
                    .into(),
                field("b", "Back up marked rows or current document"),
                field("r", "Restore and remap relation IDs"),
                Line::default(),
                if app.node().readonly {
                    "Read-only · imports and restores disabled"
                } else {
                    "Unsigned HTTP · fresh destinations only"
                }
                .fg(WARN)
                .into(),
            ];
            f.render_widget(Paragraph::new(lines), inner);
        }
        Dialog::Edit(form) => {
            let inner = modal(f, area, form.kind.label(), 14);
            let hint = match form.kind {
                Kind::Export => "All visible rows · .csv or .json · no links",
                Kind::Generate => "New .csv or .json · does not write to the node",
                Kind::Import => "Fresh collection · .csv or .json · unsigned HTTP",
                Kind::Backup => "New .json · includes outgoing dependencies",
                Kind::Restore => "Selection .json · matching empty collections",
            };
            f.render_widget(hint.fg(WARN), row(inner, 0));
            for (i, (label, input)) in form.inputs.iter().enumerate() {
                let y = (i * 3 + 2) as u16;
                f.render_widget(label.fg(ACCENT), row(inner, y));
                editor(f, row(inner, y + 1), input, form.index == i);
            }
            if let Some((name, ids)) = &form.selection {
                f.render_widget(
                    format!("{name} · {} selected", ids.len()).fg(GOOD),
                    row(inner, 5),
                );
            }
            f.render_widget(
                "Tab Next field  Enter Review  Esc Back".fg(ACCENT),
                row(inner, 11),
            );
        }
        Dialog::Waiting(..) => {
            let inner = modal(f, area, "Preparing transfer", 3);
            f.render_widget("Reading and validating…  Esc Cancel".fg(ACCENT), inner);
        }
        Dialog::Review(form, result, scroll) => {
            let (title, text, hint) = match result {
                Ok(review) => (
                    form.kind.label(),
                    review.text.as_str(),
                    if form.kind.writes_node() {
                        " y Create once  n Edit  [/] Rows  j/k Scroll  h/l Pan"
                    } else {
                        " y Save file  n Edit  j/k Scroll  h/l Pan"
                    },
                ),
                Err(reason) => (
                    "Transfer blocked",
                    reason.as_str(),
                    " Esc Edit  j/k Scroll  h/l Pan",
                ),
            };
            documents::report(f, area, title, text, *scroll, hint);
        }
    }
}
