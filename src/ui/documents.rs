use super::*;
use crate::{
    api::documents::Action,
    app::documents::{Dialog, Form, Page},
};

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    if dialog.loading() {
        let inner = modal(f, area, "Document Studio", 3);
        f.render_widget("Reading documents · Esc Cancel".fg(ACCENT), inner);
        return;
    }
    match dialog.pages.last().unwrap() {
        Page::Menu => {
            let ex = app.state().explorer.as_ref().unwrap();
            let marked = ex.marked.iter().filter(|&&m| m).count();
            let scope = if matches!(ex.view, View::Document(_)) {
                "Open document"
            } else if marked > 0 {
                "Marked rows on this page"
            } else if ex.id().is_some() {
                "Selected row"
            } else {
                "No rows · create a document"
            };
            let inner = modal(f, area, "Document Studio · F4", 14);
            let mut lines = vec![
                field("Target", app.node().name.as_str()),
                field("Collection", format!(" {}", ex.collection)),
                field("Row", ex.id().unwrap_or("—")),
                Line::default(),
                field("r", "Read fields on this row"),
                field("l", "Follow a relation from this row"),
                Line::default(),
            ];
            if app.node().readonly {
                lines.push("Read-only profile · writes disabled".fg(WARN).into());
            } else {
                lines.push(field("a", "Create one document"));
                let count = if marked > 0 && matches!(ex.view, View::Rows) {
                    marked
                } else {
                    usize::from(ex.id().is_some())
                };
                lines.push(field(
                    "u / d",
                    format!("Update / delete · {scope} ({count})"),
                ));
                lines.push(Line::default());
                lines.push("Unsigned HTTP · review before writing".fg(WARN).into());
            }
            f.render_widget(Paragraph::new(lines), inner);
        }
        Page::Fields(form) => fields(f, area, form, dialog),
        Page::Links(links, index) => {
            let inner = modal(f, area, "Related documents", 16);
            let [rows, id, keys] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .areas(inner);
            let items = links.iter().map(|link| {
                ListItem::new(Line::from(vec![
                    link.field.as_str().fg(ACCENT),
                    " → ".fg(MUTED),
                    link.collection.as_str().bold(),
                    "  ".into(),
                    link.id.as_str().into(),
                ]))
            });
            list(f, rows, Block::default(), items, *index);
            f.render_widget(links[*index].id.as_str().fg(GOOD), id);
            f.render_widget("j/k Select  Enter Follow  Esc Back".fg(ACCENT), keys);
        }
        Page::Review(review, scroll) => report(
            f,
            area,
            "Review documents",
            &review.text,
            *scroll,
            " y Apply once  n Cancel  Esc Back  j/k Scroll  h/l Pan",
        ),
        Page::Text(text, scroll) => report(
            f,
            area,
            "Document Studio",
            text,
            *scroll,
            " Esc Back  j/k Scroll  h/l Pan  Home Reset",
        ),
    }
}

pub(super) fn report(
    f: &mut Frame,
    area: Rect,
    title: &str,
    text: &str,
    scroll: (usize, u16),
    hint: &str,
) {
    let [body, keys] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    let block = panel(title, true);
    let inner = block.inner(body);
    f.render_widget(Clear, area);
    f.render_widget(block, body);
    let lines = text
        .lines()
        .skip(scroll.0)
        .take(inner.height.into())
        .map(output_line)
        .collect::<Vec<_>>();
    f.render_widget(Paragraph::new(lines).scroll((0, scroll.1)), inner);
    f.render_widget(hint.fg(WARN), keys);
}

fn fields(f: &mut Frame, area: Rect, form: &Form, dialog: &Dialog) {
    let record = &form.record;
    let action = match form.action {
        None => "Read",
        Some(Action::Create) => "Create",
        Some(Action::Update) => "Update",
        Some(Action::Delete) => unreachable!(),
    };
    let title = format!("{action} · {}", record.collection);
    f.render_widget(Clear, area);
    if let Some(draft) = &dialog.draft {
        let (label, hint) = if draft.json {
            (
                format!("{title} · JSON object"),
                " F5 Use object  Ctrl-U Clear  Esc Discard",
            )
        } else {
            let field = &record.fields[form.index];
            let syntax = if field.text() {
                "plain text"
            } else {
                "JSON value"
            };
            (
                format!("{} · {} · {syntax}", field.name, field.label()),
                " Enter Use value  Ctrl-U Clear  Esc Discard",
            )
        };
        let [body, keys] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
        let block = panel(&label, true);
        let inner = block.inner(body);
        f.render_widget(block, body);
        draft.editor.draw(f, inner, true);
        f.render_widget(hint.fg(ACCENT), keys);
        return;
    }
    let [scope, body, status, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    match record.rows.as_slice() {
        [] => f.render_widget(
            " New document · omitted fields use server defaults".fg(MUTED),
            scope,
        ),
        [row] => f.render_widget(field(" ID", row["_docID"].as_str().unwrap()), scope),
        rows => f.render_widget(
            format!(" {} documents · same changes on each row", rows.len()).fg(WARN),
            scope,
        ),
    }
    let items = record.fields.iter().map(|field| {
        let draft = form.values.get(&field.name);
        let value = draft.or_else(|| form.current(&field.name));
        let label = match value {
            Some(v) => v.to_string(),
            None if record.rows.is_empty() => "—".into(),
            None => "(mixed)".into(),
        };
        ListItem::new(Line::from(vec![
            if draft.is_some() {
                "+ ".fg(GOOD)
            } else if !field.writable {
                "· ".fg(MUTED)
            } else {
                "  ".into()
            },
            format!("{:<16} ", field.name).fg(ACCENT),
            format!("{:<12} ", field.label()).fg(MUTED),
            if draft.is_some() {
                label.fg(GOOD)
            } else {
                label.into()
            },
        ]))
    });
    list(f, body, panel(&title, true), items, form.index);
    if form.action.is_none() {
        f.render_widget(
            " Stored fields · relations open separately".fg(MUTED),
            status,
        );
        f.render_widget(
            " j/k Select  Enter Inspect  l Relations  Esc Back".fg(ACCENT),
            keys,
        );
    } else {
        f.render_widget(
            format!(
                " {} staged · n Null  Backspace Omit  · = locked",
                form.values.len()
            )
            .fg(WARN),
            status,
        );
        f.render_widget(
            " j/k Select  Enter Edit  F2 JSON  F5 Review  Esc Back".fg(ACCENT),
            keys,
        );
    }
}
