use super::documents::report;
use super::*;
use crate::{api::ranking::Kind, app::advanced::Dialog};

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    let state = app.state();
    let studio = &state.advanced;
    let controls = " Esc Back  j/k Scroll  h/l Pan  Home Reset";
    match dialog {
        Dialog::Menu => {
            let inner = modal(f, area, "Advanced Query Studio · F12 · Esc close", 15);
            let mut lines = vec![
                field("Target", app.node().name.as_str()),
                field("Endpoint", app.node().url.as_str()),
                Line::default(),
            ];
            if let Some(tx) = &studio.transaction {
                lines.push(Line::from(tx.label()).fg(WARN));
                lines.push(field("p / o", "Pending requests / check outcome"));
                if tx.locked() {
                    lines.push(Line::from("Outcome unresolved · inspect only").fg(WARN));
                    lines.push(field("f", "Forget local tracking only"));
                    lines.push(Line::from("No resubmission. Verify data on the node.").fg(WARN));
                } else {
                    lines.push(field("g / r", "Edit draft / run inside transaction"));
                    if tx.can_commit() {
                        lines.push(field("c", "Review commit"));
                    }
                    lines.push(field("d", "Review discard"));
                    lines.push(Line::default());
                    lines.push(Line::from("Only r uses this transaction.").fg(WARN));
                    lines.push(Line::from("Finish before quitting or restarting the node."));
                }
            } else {
                let actor = if state.query.signed {
                    format!(
                        "Signed · {}",
                        state.identity.as_deref().unwrap_or("alias required")
                    )
                } else {
                    "Unsigned HTTP".into()
                };
                lines.extend([
                    field("g", "Edit GraphQL draft · F12 to return"),
                    field("p", "Profile draft vs another node"),
                    field("v", "Vector similarity · COSINE"),
                    field("t", "Full-text search · BM25"),
                    Line::default(),
                    field("b", "Begin transaction"),
                    field("Identity", actor.fg(GOOD)),
                    Line::default(),
                    Line::from("Analysis requires unsigned mode (g → F8).").fg(MUTED),
                ]);
            }
            f.render_widget(Paragraph::new(lines), inner);
        }
        Dialog::Pick(selected) => {
            let block = panel("Compare with · j/k Select · Enter Review · Esc Back", true);
            let rows = app
                .workspace
                .config
                .nodes
                .iter()
                .zip(&app.states)
                .enumerate()
                .map(|(i, (node, other))| {
                    let label = if i == app.selected {
                        "source"
                    } else if node.readonly {
                        "read only"
                    } else if other.busy {
                        "busy"
                    } else if other.query.signed {
                        "signed"
                    } else if other.advanced.transaction.is_some() {
                        "transaction"
                    } else {
                        "unsigned"
                    };
                    ListItem::new(format!("{label:12} {} · {}", node.name, node.url))
                });
            f.render_widget(Clear, area);
            f.render_stateful_widget(
                List::new(rows)
                    .block(block)
                    .highlight_style(Style::new().black().bg(ACCENT))
                    .highlight_symbol("› "),
                area,
                &mut ListState::default().with_selected(Some(*selected)),
            );
        }
        Dialog::Search(kind) => {
            let [body, hint, keys] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(2),
                Constraint::Length(1),
            ])
            .areas(area);
            let (title, sample) = match kind {
                Kind::Vector => (
                    "Vector similarity · COSINE",
                    "RankStory embedding 2\n[1,0,0]",
                ),
                Kind::Text => ("Full-text search · BM25", "RankStory body 2\ndune"),
            };
            let block = panel(title, true);
            let inner = block.inner(body);
            f.render_widget(Clear, area);
            f.render_widget(block, body);
            studio.editor(*kind).draw(f, inner, true);
            f.render_widget(
                Paragraph::new(format!(
                    " Collection field [limit]    e.g. {}",
                    sample.replace('\n', "\n Next line                       ")
                ))
                .fg(MUTED),
                hint,
            );
            f.render_widget(
                " F5 Review  Enter New line  Ctrl-U Clear  Esc Back".fg(ACCENT),
                keys,
            );
        }
        Dialog::Review(review) => report(
            f,
            area,
            "Review · Advanced Query Studio",
            &review.text,
            review.scroll,
            " y Confirm once  n/Esc Back  j/k Scroll  h/l Pan  Home Reset",
        ),
        Dialog::Waiting => report(
            f,
            area,
            "Advanced Query Studio",
            "Running…",
            (0, 0),
            " Esc Leave · request continues on the original node",
        ),
        Dialog::Pending(scroll) => {
            if let Some(tx) = &studio.transaction {
                report(
                    f,
                    area,
                    "Submitted mutations · local record, not a server diff",
                    tx.pending(),
                    *scroll,
                    controls,
                )
            }
        }
        Dialog::Report(scroll) => report(
            f,
            area,
            "Query Studio · result",
            &state.output,
            *scroll,
            controls,
        ),
    }
}
