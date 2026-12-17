use super::*;
use crate::{
    api::topology::{Link, Owner, Profile},
    app::topology::Map,
    config::Node,
};

fn status(row: &Profile) -> (&'static str, Color) {
    if row.active_error.is_some() && row.push_error.is_some() && row.addresses.is_err() {
        ("Unavailable", BAD)
    } else if row.active_error.is_some()
        || row.push_error.is_some()
        || row.collections.is_err()
        || row.documents.is_err()
        || !row.addresses.as_ref().is_ok_and(|a| !a.is_empty())
    {
        ("Partial", WARN)
    } else if row.links.iter().any(|l| l.active) {
        ("Linked", GOOD)
    } else {
        ("Isolated", MUTED)
    }
}

fn label<'a>(link: &'a Link, nodes: &'a [Node]) -> Span<'a> {
    match link.owner {
        Owner::Profile(i) => nodes[i].name.as_str().bold(),
        Owner::Ambiguous => "Multiple profiles".fg(WARN),
        Owner::External => {
            let id = &link.id;
            if id.len() > 14 && id.is_ascii() {
                format!("…{}", &id[id.len() - 12..]).fg(MUTED)
            } else {
                id.as_str().fg(MUTED)
            }
        }
    }
}

pub(super) fn draw(f: &mut Frame, app: &App, map: &Map, area: Rect) {
    let nodes = &app.workspace.config.nodes;
    let node = &nodes[map.focus];
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    if map.timeline.visible {
        let timeline = &map.timeline;
        let [prompt, filter] =
            Layout::horizontal([Constraint::Length(2), Constraint::Fill(1)]).areas(header);
        f.render_widget(" /".fg(ACCENT), prompt);
        editor(f, filter, &timeline.filter, timeline.filtering);
        let title = format!(
            "Timeline · {} · SSE {} · newest first",
            node.name, timeline.status
        );
        let block = panel(&title, true);
        let inner = block.inner(body);
        f.render_widget(block, body);
        let (skip, pan) = timeline.scroll;
        let lines: Vec<_> = timeline
            .entries
            .iter()
            .filter(|line| line.contains(timeline.filter.value()))
            .skip(skip)
            .take(inner.height as usize)
            .map(|line| Line::raw(line.as_str()))
            .collect();
        if lines.is_empty() {
            f.render_widget("No entries here · Home resets scroll".fg(WARN), inner);
        } else {
            f.render_widget(Paragraph::new(lines).scroll((0, pan)), inner);
        }
        let keys = if timeline.filtering {
            " Case-sensitive filter · Ctrl-U Clear  Enter/Esc Finish"
        } else if map.paused {
            " Snapshots paused · / Filter  j/k Scroll  h/l Pan  Esc Map"
        } else {
            " e Stream on/off  / Filter  j/k Scroll  h/l Pan  Esc Map"
        };
        f.render_widget(keys.fg(ACCENT), footer);
        return;
    }
    if let Some((text, scroll)) = &map.detail {
        f.render_widget(
            Paragraph::new(text.as_str())
                .wrap(Wrap { trim: false })
                .scroll((*scroll, 0))
                .block(panel("Topology · frozen evidence", true)),
            body,
        );
        f.render_widget(" j/k Scroll  Home Reset  Esc Map".fg(ACCENT), footer);
        return;
    }
    let mode = if map.loading() {
        "Refreshing"
    } else if map.paused {
        "Paused"
    } else {
        "Auto"
    };
    let age = map
        .sampled
        .map(|at| format!(" · {}s ago", at.elapsed().as_secs()))
        .unwrap_or_default();
    f.render_widget(
        Line::from(vec![
            " TOPOLOGY ".black().bg(ACCENT).bold(),
            format!(" {mode}{age}  ").fg(WARN),
            "Command target: ".fg(MUTED),
            app.node().name.as_str().bold(),
        ]),
        header,
    );
    f.render_widget(
        " Tab Node j/k Peer Enter Follow i Info t Timeline p Pause r Esc".fg(ACCENT),
        footer,
    );
    let Some(profile) = map.rows.get(map.focus) else {
        let message = if map.loading() {
            "Reading workspace peer lists and replicators…"
        } else {
            "Paused before first sample · r to read once"
        };
        f.render_widget(
            Paragraph::new(message).block(panel("Network map", true)),
            body,
        );
        return;
    };
    let graph = if area.width >= 94 {
        let [rail, graph] =
            Layout::horizontal([Constraint::Length(26), Constraint::Fill(1)]).areas(body);
        let profiles = nodes.iter().zip(&map.rows).map(|(n, row)| {
            let (state, color) = status(row);
            ListItem::new(Line::from(vec![
                format!("{state:<12}").fg(color),
                n.name.as_str().bold(),
            ]))
        });
        list(f, rail, panel("Profiles · Tab", false), profiles, map.focus);
        graph
    } else {
        body
    };
    let (state, color) = status(profile);
    let block = panel(
        &format!(
            "{} / {} · {} · {state}",
            map.focus + 1,
            nodes.len(),
            node.name
        ),
        true,
    );
    let inner = block.inner(graph);
    f.render_widget(block, graph);
    let [counts, subscriptions, canvas, info, legend] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    let total = |failed, count: usize| {
        if failed {
            "?".to_owned()
        } else {
            count.to_string()
        }
    };
    let active = total(
        profile.active_error.is_some(),
        profile.links.iter().filter(|l| l.active).count(),
    );
    let pushes = total(
        profile.push_error.is_some(),
        profile.links.iter().filter(|l| l.push).count(),
    );
    f.render_widget(
        Line::from(vec![
            format!(
                " {active} active · {pushes} push target{}  ",
                if pushes == "1" { "" } else { "s" }
            )
            .fg(color),
            node.url.as_str().fg(MUTED),
        ]),
        counts,
    );
    let subs = |items: &anyhow::Result<Vec<String>>| {
        items
            .as_ref()
            .map_or_else(|_| "?".to_owned(), |v| v.len().to_string())
    };
    f.render_widget(
        format!(
            " SUB {} collections · {} documents   m Compare heads",
            subs(&profile.collections),
            subs(&profile.documents)
        )
        .fg(ACCENT),
        subscriptions,
    );
    f.render_widget(
        " ACTIVE = observed peer   PUSH = configured, not delivery".fg(MUTED),
        legend,
    );
    if profile.links.is_empty() {
        let reason = if profile.active_error.is_some() || profile.push_error.is_some() {
            "Peer evidence unavailable · i for details"
        } else {
            "No active peers or configured push targets"
        };
        f.render_widget(
            Line::from(reason).centered().fg(color),
            row(canvas, canvas.height / 2),
        );
        return;
    }
    let capacity = usize::from(canvas.height / 2);
    let start = map
        .link
        .saturating_sub(capacity / 2)
        .min(profile.links.len().saturating_sub(capacity));
    let visible = &profile.links[start..(start + capacity).min(profile.links.len())];
    let [source, tree, targets] = Layout::horizontal([
        Constraint::Length((canvas.width / 4).min(24)),
        Constraint::Length(6),
        Constraint::Fill(1),
    ])
    .areas(canvas);
    let middle = canvas.height / 2;
    f.render_widget(
        Paragraph::new(node.name.as_str())
            .centered()
            .block(panel("Focus", true).border_style(color)),
        Rect::new(source.x, source.y + middle - 1, source.width, 3),
    );
    let offset = middle - (visible.len() as u16 - 1);
    for y in offset..=middle * 2 - offset {
        let i = usize::from(y - offset) / 2;
        let branch = (y - offset).is_multiple_of(2);
        let line = match (y == middle, branch, i == 0, i + 1 == visible.len()) {
            (true, true, true, true) => "─────→",
            (true, true, _, _) => "──┼──→",
            (true, false, _, _) => "──┤",
            (_, true, true, _) => "  ┌──→",
            (_, true, _, true) => "  └──→",
            (_, true, _, _) => "  ├──→",
            _ => "  │",
        };
        let selected = start + i == map.link;
        f.render_widget(
            line.fg(if selected && branch { ACCENT } else { MUTED }),
            row(tree, y),
        );
        if !branch {
            continue;
        }
        let link = &visible[i];
        let mut spans = vec![
            if link.active {
                " ACTIVE ".fg(GOOD)
            } else if profile.active_error.is_some() {
                "   ?    ".fg(WARN)
            } else {
                "   —    ".fg(MUTED)
            },
            if link.push {
                "PUSH  ".light_magenta()
            } else if profile.push_error.is_some() {
                " ?    ".fg(WARN)
            } else {
                " —    ".fg(MUTED)
            },
            label(link, nodes),
        ];
        if link.observers > 1 {
            spans.push(format!(" · seen ×{}", link.observers).fg(ACCENT));
        }
        let mut peer = Line::from(spans);
        if selected {
            peer = peer.bg(Color::Rgb(35, 54, 71)).bold();
        }
        f.render_widget(peer, row(targets, y));
    }
    f.render_widget(
        Line::from(vec![
            format!(" {}/{}  ", map.link + 1, profile.links.len()).fg(ACCENT),
            profile.links[map.link].id.as_str().fg(MUTED),
        ]),
        info,
    );
}
