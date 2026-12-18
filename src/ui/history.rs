use super::*;
use crate::app::history::{Browser, Dialog, Page};

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, dialog: &Dialog) {
    let [header, body] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let node = app.node();
    f.render_widget(
        Line::from(vec![
            " TIME TRAVEL ".black().bg(ACCENT).bold(),
            if node.readonly {
                " READ ONLY ".black().bg(WARN)
            } else {
                " ".into()
            },
            node.name.as_str().bold(),
            "  ".into(),
            node.url.as_str().fg(ACCENT),
        ]),
        header,
    );
    if dialog.loading() {
        let inner = modal(f, body, "Document Time Travel", 3);
        f.render_widget("Reading evidence · Esc Cancel".fg(ACCENT), inner);
        return;
    }
    match dialog.pages.last().unwrap() {
        Page::Graph(browser) => graph(f, body, browser, node.readonly),
        Page::Fields(fields, index) => {
            let [rows, keys] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(body);
            list(
                f,
                rows,
                panel(
                    "Restore one LWW field · non-null, changed values only",
                    true,
                ),
                fields.iter().map(|s| ListItem::new(s.as_str())),
                *index,
            );
            f.render_widget(
                " j/k Select  Enter Verify path and review  Esc Back".fg(ACCENT),
                keys,
            );
        }
        Page::Report(text, scroll) => documents::report(
            f,
            body,
            "Document Time Travel",
            text,
            *scroll,
            " Esc Back  j/k Scroll  h/l Pan  Home Reset",
        ),
        Page::Review(plan, scroll) => documents::report(
            f,
            body,
            "Review restore · history is preserved",
            &plan.text,
            *scroll,
            " y Apply once  n Cancel  Esc Back  j/k Scroll  h/l Pan",
        ),
    }
}

fn graph(f: &mut Frame, area: Rect, browser: &Browser, readonly: bool) {
    let history = &browser.history;
    let [identity, chart, detail, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(5),
        Constraint::Length(2),
    ])
    .areas(area);
    f.render_widget(
        Line::from(vec![
            format!(" {}  ", history.collection).bold(),
            history.id.as_str().fg(ACCENT),
        ]),
        identity,
    );
    let status = if history.graph.complete {
        "observed · p to verify path"
    } else {
        "INCOMPLETE · no restore"
    };
    let block = panel(
        &format!("Merkle DAG · {} commits · {status}", history.commits.len()),
        true,
    );
    let inner = block.inner(chart);
    f.render_widget(block, chart);
    let n = usize::from(inner.height);
    let start = browser
        .selected
        .saturating_sub(n / 2)
        .min(history.commits.len().saturating_sub(n));
    let rows = history
        .graph
        .rows
        .iter()
        .enumerate()
        .skip(start)
        .take(n)
        .map(|(i, text)| {
            let c = &history.commits[i];
            let pin = if browser.pinned == Some(i) {
                "◆ "
            } else {
                "  "
            };
            let mut spans = vec![
                pin.fg(WARN),
                text.as_str().fg(if c.head {
                    GOOD
                } else if c.parents.len() > 1 {
                    ACCENT
                } else {
                    Color::Reset
                }),
            ];
            for field in &c.fields {
                spans.push("  ".into());
                spans.push(field.name.as_str().fg(ACCENT));
            }
            let line = Line::from(spans);
            if browser.selected == i {
                line.bg(Color::Rgb(35, 54, 71)).bold()
            } else {
                line
            }
        })
        .collect::<Vec<_>>();
    f.render_widget(Paragraph::new(rows).scroll((0, browser.pan)), inner);
    let selected = browser.selected;
    let c = &history.commits[selected];
    let pin = match browser.pinned {
        Some(i) => format!(
            "Pin #{} → #{} · {}",
            i + 1,
            selected + 1,
            history.graph.relation(i, selected)
        ),
        None => format!(
            "Selected #{} · {} field links",
            selected + 1,
            c.fields.len()
        ),
    };
    let info = vec![
        Line::from(c.cid.as_str().fg(ACCENT)),
        Line::from(history.graph.describe(selected)),
        Line::from(pin.fg(WARN)),
    ];
    f.render_widget(
        Paragraph::new(info)
            .block(panel("Evidence", false))
            .scroll((0, browser.pan)),
        detail,
    );
    let restore = if readonly { "Read only" } else { "r Restore" };
    f.render_widget(Paragraph::new(format!(" j/k Select  Enter Fields  Space Pin  d Diff  p Proof\n h/l Pan  Home/End First/last  {restore}  Esc Back")).fg(ACCENT),keys);
}
