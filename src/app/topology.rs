mod timeline;
use super::*;
use crate::api::topology::{self, Owner, Profile};
use crossterm::event::{Event, KeyCode::*, KeyEvent};
use std::fmt::Write;
pub use timeline::StreamEvent;
use timeline::Timeline;
use tui_input::backend::crossterm::EventHandler;

pub struct Map {
    pub rows: Vec<Profile>,
    pub focus: usize,
    pub link: usize,
    pub paused: bool,
    pub detail: Option<(String, u16)>,
    pub sampled: Option<Instant>,
    pub timeline: Timeline,
    task: Option<(u64, JoinHandle<()>)>,
}

impl Drop for Map {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Map {
    pub fn loading(&self) -> bool {
        self.task.is_some()
    }

    fn cancel(&mut self) {
        if let Some((_, task)) = self.task.take() {
            task.abort();
        }
    }

    fn inspect(&self, node: &Node) -> Option<String> {
        let row = self.rows.get(self.focus)?;
        let mut text = format!("{} · {}\n", node.name, node.url);
        if let Some(link) = row.links.get(self.link) {
            writeln!(text, "Peer: {}", link.id).unwrap();
            let evidence = |yes, failed| {
                if yes {
                    "yes"
                } else if failed {
                    "unknown"
                } else {
                    "no"
                }
            };
            writeln!(
                text,
                "Active: {} · Push target: {} · Seen by {} profile(s)",
                evidence(link.active, row.active_error.is_some()),
                evidence(link.push, row.push_error.is_some()),
                link.observers
            )
            .unwrap();
            if link.push {
                match &link.collections {
                    Some(ids) if ids.is_empty() => text.push_str("No push collection IDs listed\n"),
                    Some(ids) => {
                        for id in ids {
                            writeln!(text, "Push collection ID: {id}").unwrap();
                        }
                    }
                    None => text.push_str("Push collection IDs unavailable\n"),
                }
            }
        }
        for (label, list) in [
            ("Collection", &row.collections),
            ("Document", &row.documents),
        ] {
            match list {
                Ok(items) => {
                    writeln!(text, "{label} subscriptions: {}", items.len()).unwrap();
                    for item in items {
                        writeln!(text, "  {item}").unwrap();
                    }
                }
                Err(error) => {
                    writeln!(text, "{label} subscriptions unavailable: {error:#}").unwrap()
                }
            }
        }
        match &row.addresses {
            Ok(addresses) if addresses.is_empty() => text.push_str("No advertised addresses\n"),
            Ok(addresses) => {
                for address in addresses {
                    writeln!(text, "Local address: {address}").unwrap();
                }
            }
            Err(e) => writeln!(text, "Addresses unavailable: {e:#}").unwrap(),
        }
        for (label, error) in [
            ("Peers", &row.active_error),
            ("Replicators", &row.push_error),
        ] {
            if let Some(error) = error {
                writeln!(text, "{label} unavailable: {error}").unwrap();
            }
        }
        Some(text)
    }
}

impl App {
    pub(super) fn open_map(&mut self) {
        self.mode = Mode::Lab(lab::Dialog::Map(Box::new(Map {
            rows: Vec::new(),
            focus: self.selected,
            link: 0,
            paused: false,
            detail: None,
            sampled: None,
            timeline: Timeline::default(),
            task: None,
        })));
        self.refresh_map(true);
    }

    pub fn refresh_map(&mut self, manual: bool) {
        let Mode::Lab(lab::Dialog::Map(map)) = &mut self.mode else {
            return;
        };
        if map.loading() || map.detail.is_some() || (!manual && map.paused) {
            return;
        }
        self.resolution += 1;
        let token = self.resolution;
        let (nodes, client, tx, id) = (
            self.workspace.config.nodes.clone(),
            self.client.clone(),
            self.tx.clone(),
            self.states[self.selected].id,
        );
        map.task = Some((
            token,
            tokio::spawn(async move {
                let rows = topology::snapshot(&client, &nodes).await;
                let _ = tx.send(Message(id, Update::Topology(token, rows))).await;
            }),
        ));
    }

    pub(super) fn map_received(&mut self, token: u64, rows: Vec<Profile>) {
        if let Mode::Lab(lab::Dialog::Map(map)) = &mut self.mode
            && matches!(map.task,Some((pending,_)) if pending == token)
        {
            map.task = None;
            map.link = map
                .rows
                .get(map.focus)
                .and_then(|row| row.links.get(map.link))
                .and_then(|selected| {
                    rows[map.focus]
                        .links
                        .iter()
                        .position(|link| link.id == selected.id)
                })
                .unwrap_or_default();
            map.timeline
                .observe(&self.workspace.config.nodes, &map.rows, &rows);
            map.rows = rows;
            map.sampled = Some(Instant::now());
        }
    }

    pub(super) fn map_key(&mut self, mut map: Box<Map>, event: KeyEvent) {
        let key = event.code;
        if map.timeline.visible {
            let timeline = &mut map.timeline;
            if timeline.filtering {
                match key {
                    Enter | Esc => timeline.filtering = false,
                    _ => {
                        timeline.filter.handle_event(&Event::Key(event));
                    }
                }
            } else {
                match key {
                    Char('/') => {
                        timeline.scroll = (0, 0);
                        timeline.filtering = true;
                    }
                    Esc | Char('t') => {
                        timeline.stop();
                        timeline.visible = false;
                    }
                    Char('e') => self.toggle_events(&mut map),
                    _ => input::scroll_report(key, &mut timeline.scroll),
                }
            }
            self.mode = Mode::Lab(lab::Dialog::Map(map));
            return;
        }
        if let Some((_, scroll)) = &mut map.detail {
            match key {
                Esc | Char('i') => map.detail = None,
                Down | Char('j') => *scroll = scroll.saturating_add(1),
                Up | Char('k') => *scroll = scroll.saturating_sub(1),
                Home => *scroll = 0,
                _ => (),
            }
            self.mode = Mode::Lab(lab::Dialog::Map(map));
            return;
        }
        let nodes = &self.workspace.config.nodes;
        let links = map
            .rows
            .get(map.focus)
            .map_or(&[][..], |row| row.links.as_slice());
        let last = links.len().saturating_sub(1);
        match key {
            Esc => return,
            Tab | Right | BackTab | Left => {
                let step = if matches!(key, Tab | Right) {
                    1
                } else {
                    nodes.len() - 1
                };
                map.focus = (map.focus + step) % nodes.len();
                map.link = 0;
            }
            Down | Char('j') => map.link = (map.link + 1).min(last),
            Up | Char('k') => map.link = map.link.saturating_sub(1),
            PageDown => map.link = (map.link + 10).min(last),
            PageUp => map.link = map.link.saturating_sub(10),
            Home => map.link = 0,
            End => map.link = last,
            Enter | Char('i') => {
                if key == Enter
                    && let Some(Owner::Profile(index)) = links.get(map.link).map(|l| l.owner)
                {
                    map.focus = index;
                    map.link = 0;
                } else {
                    map.detail = map.inspect(&nodes[map.focus]).map(|text| (text, 0));
                    if map.detail.is_some() {
                        map.cancel();
                    }
                }
            }
            Char('t') => {
                map.timeline.visible = true;
                map.timeline.scroll = (0, 0);
            }
            Char('m') => return self.open_lab_form(lab::Task::Compare),
            Char('p') => {
                map.paused = !map.paused;
                if map.paused {
                    map.cancel();
                }
            }
            _ => (),
        }
        let refresh = key == Char('r') || (key == Char('p') && !map.paused);
        self.mode = Mode::Lab(lab::Dialog::Map(map));
        if refresh {
            self.refresh_map(true);
        }
    }
}
