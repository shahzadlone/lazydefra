use super::*;
use crate::{api::studio::Kind, app::studio::Dialog::*};

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &crate::app::studio::Dialog) {
    let node = app.node();
    match dialog {
        Menu => {
            let inner = modal(f, area, "Schema Studio · F9", 14);
            let rows = vec![
                field("Target", node.name.as_str()),
                field("Endpoint", node.url.as_str()),
                Line::default(),
                field("g", "Relationship map"),
                field("c", "Compare with another profile"),
                field("l", "Lens / WASM manifest · local preview only"),
                Line::default(),
                if node.readonly {
                    "Read-only · changes disabled".fg(WARN)
                } else {
                    "Changes · unsigned HTTP · review before applying".fg(WARN)
                }
                .into(),
                field("a", "Add collections from GraphQL SDL"),
                field("m", "Migrate fields · JSON Patch"),
                field("i / d", "Create / drop an index"),
            ];
            f.render_widget(Paragraph::new(rows), inner);
        }
        Compare(index) => {
            let inner = modal(f, area, "Compare schemas · read only", 9);
            let other = &app.workspace.config.nodes[*index];
            f.render_widget(
                Paragraph::new(vec![
                    field("From", node.name.as_str()),
                    field("", node.url.as_str()),
                    Line::default(),
                    field("To", other.name.as_str()),
                    field("", other.url.as_str()),
                    Line::default(),
                    "j/k Profile  Enter Compare  Esc Back".fg(ACCENT).into(),
                ]),
                inner,
            );
        }
        Waiting(..) => {
            let inner = modal(f, area, "Preparing preview", 3);
            f.render_widget("Reading schema · Esc Cancel".fg(ACCENT), inner);
        }
        Edit(kind) => {
            let (title, example) = match kind {
                Kind::Add => ("Add collections · SDL", "type Book { title: String }"),
                Kind::Index => (
                    "Create index · collection index field",
                    "Book byTitle title",
                ),
                Kind::Drop => ("Drop index · collection index", "Book byTitle"),
                Kind::Patch => (
                    "Migrate · JSON Patch",
                    r#"[{"op":"add","path":"/Book/Fields/-","value":{"Name":"year","Kind":4}}]"#,
                ),
                Kind::Lens => (
                    "Lens manifest · local preview only",
                    "SourceCollectionVersionID, DestinationCollectionVersionID, Lenses",
                ),
            };
            let [body, example_area, keys] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(2),
                Constraint::Length(1),
            ])
            .areas(area);
            let block = panel(title, true);
            let inner = block.inner(body);
            f.render_widget(Clear, area);
            f.render_widget(block, body);
            if let Some(editor) = app.state().drafts.get(*kind) {
                editor.draw(f, inner, true)
            } else {
                f.set_cursor_position(inner.as_position());
            }
            f.render_widget(
                Paragraph::new(format!(" Example: {example}"))
                    .fg(MUTED)
                    .wrap(Wrap { trim: false }),
                example_area,
            );
            f.render_widget(
                " F5 Preview  Ctrl-U Clear  Enter New line  Esc Back".fg(ACCENT),
                keys,
            );
        }
        Review(_, review, scroll) => {
            let [body, keys] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
            let (title, hint) = if review.plan.is_some() {
                (
                    "Review schema change",
                    " y Apply once  n/Esc Edit  j/k Scroll  h/l Pan  Home Reset",
                )
            } else {
                (
                    "Preview only · no write",
                    " Esc Edit  j/k Scroll  h/l Pan  Home Reset",
                )
            };
            let block = panel(title, true);
            let inner = block.inner(body);
            f.render_widget(Clear, area);
            f.render_widget(block, body);
            let lines = review
                .text
                .lines()
                .skip(scroll.0)
                .take(inner.height.into())
                .map(output_line)
                .collect::<Vec<_>>();
            f.render_widget(Paragraph::new(lines).scroll((0, scroll.1)), inner);
            f.render_widget(hint.fg(WARN), keys);
        }
    }
}
