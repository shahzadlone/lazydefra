use super::*;
use crate::api::topology::Link;
use std::collections::{HashMap, VecDeque};

const HISTORY: usize = 200;

pub enum StreamEvent {
    Message(String),
    End(Result<()>),
}

pub struct Timeline {
    start: Instant,
    pub entries: VecDeque<String>,
    pub visible: bool,
    pub filtering: bool,
    pub filter: Input,
    pub scroll: (usize, u16),
    pub status: &'static str,
    stream: Option<(u64, JoinHandle<()>)>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            entries: VecDeque::new(),
            visible: false,
            filtering: false,
            filter: Input::default(),
            scroll: (0, 0),
            status: "Off",
            stream: None,
        }
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Timeline {
    pub fn stop(&mut self) {
        if let Some((_, task)) = self.stream.take() {
            task.abort();
        }
        self.status = "Off";
    }

    fn record(&mut self, profile: &str, message: &str) {
        if self.entries.len() == HISTORY {
            self.entries.pop_back();
        }
        self.entries.push_front(format!(
            "+{:>4}s  {profile:.96}  {message:.512}",
            self.start.elapsed().as_secs()
        ));
    }

    // Compare transport IDs, not changing profile labels or sort positions. A
    // failed list is a gap: neither side of it can establish a link change.
    pub fn observe(&mut self, nodes: &[Node], before: &[Profile], after: &[Profile]) {
        if before.is_empty() {
            self.record("Map", "First snapshot · changes appear after refresh");
            return;
        }
        for ((node, old), new) in nodes.iter().zip(before).zip(after) {
            let mut prior: HashMap<_, _> = old
                .links
                .iter()
                .map(|link| (link.id.as_str(), link))
                .collect();
            let active = old.active_error.is_none() && new.active_error.is_none();
            let push = old.push_error.is_none() && new.push_error.is_none();
            for (label, was, now) in [
                (
                    "Peers",
                    old.active_error.is_none(),
                    new.active_error.is_none(),
                ),
                (
                    "Replicators",
                    old.push_error.is_none(),
                    new.push_error.is_none(),
                ),
            ] {
                if was != now {
                    self.record(
                        &node.name,
                        &format!(
                            "{label} {}",
                            if now { "readable again" } else { "unavailable" }
                        ),
                    );
                }
            }
            let mut change = |link: &Link, a: Option<&Link>, b: Option<&Link>| {
                let mut emit = |text: &str| {
                    let name = match link.owner {
                        Owner::Profile(i) => nodes[i].name.as_str(),
                        _ => "peer",
                    };
                    self.record(&node.name, &format!("{text} {name:.96} · {:.256}", link.id));
                };
                if active && a.is_some_and(|l| l.active) != b.is_some_and(|l| l.active) {
                    emit(if b.is_some_and(|l| l.active) {
                        "ACTIVE +"
                    } else {
                        "ACTIVE −"
                    });
                }
                if push && a.is_some_and(|l| l.push) != b.is_some_and(|l| l.push) {
                    emit(if b.is_some_and(|l| l.push) {
                        "PUSH +"
                    } else {
                        "PUSH −"
                    });
                }
            };
            for link in &new.links {
                change(link, prior.remove(link.id.as_str()), Some(link));
            }
            for link in prior.into_values() {
                change(link, Some(link), None);
            }
        }
    }
}

impl App {
    pub(super) fn toggle_events(&mut self, map: &mut Map) {
        let timeline = &mut map.timeline;
        if timeline.stream.is_some() {
            timeline.stop();
            return;
        }
        if map.paused {
            timeline.status = "Resume first";
            return;
        }
        self.resolution += 1;
        let token = self.resolution;
        let node = self.workspace.config.nodes[map.focus].clone();
        let tx = self.tx.clone();
        let id = self.state().id;
        timeline.status = "Opening";
        let task = tokio::spawn(async move {
            let (send, mut receive) = mpsc::channel(4);
            let forward = async {
                while let Some(line) = receive.recv().await {
                    if tx
                        .send(Message(
                            id,
                            Update::Replication(token, StreamEvent::Message(line)),
                        ))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            };
            let (result, ()) = tokio::join!(api::events::follow(&node, send), forward);
            let _ = tx
                .send(Message(
                    id,
                    Update::Replication(token, StreamEvent::End(result)),
                ))
                .await;
        });
        timeline.stream = Some((token, task));
    }

    pub(in crate::app) fn replication_event(&mut self, token: u64, event: StreamEvent) {
        let Mode::Lab(lab::Dialog::Map(map)) = &mut self.mode else {
            return;
        };
        let timeline = &mut map.timeline;
        if !matches!(timeline.stream,Some((current,_)) if current == token) {
            return;
        }
        let name = &self.workspace.config.nodes[map.focus].name;
        match event {
            StreamEvent::Message(line) if line.is_empty() => {
                timeline.status = "Live";
                timeline.record(name, "Event stream opened");
            }
            StreamEvent::End(result) => {
                timeline.stream = None;
                timeline.status = if result.is_ok() {
                    "Ended"
                } else {
                    "Unavailable"
                };
                timeline.record(name, &format!("Event stream: {}", timeline.status));
            }
            StreamEvent::Message(text) => timeline.record(name, &text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_do_not_create_peer_changes_or_hide_known_push_changes() {
        let nodes = [Node {
            name: "alpha".into(),
            url: "http://localhost:9181".into(),
            rootdir: None,
            readonly: true,
            start_args: vec![],
        }];
        let snapshot = |active: Option<bool>, push: bool| {
            [Profile {
                addresses: Ok(vec![]),
                collections: Ok(vec![]),
                documents: Ok(vec![]),
                active_error: active.is_none().then(|| "offline".into()),
                push_error: None,
                links: if active == Some(true) || push {
                    vec![Link {
                        id: "beta".into(),
                        owner: Owner::External,
                        active: active == Some(true),
                        push,
                        collections: None,
                        observers: 0,
                    }]
                } else {
                    vec![]
                },
            }]
        };
        let before = snapshot(Some(true), false);
        let gap = snapshot(None, true);
        let after = snapshot(Some(false), true);
        let mut log = Timeline::default();
        log.observe(&nodes, &before, &gap);
        log.observe(&nodes, &gap, &after);
        assert!(log.entries.iter().all(|line| !line.contains("ACTIVE")));
        assert!(
            log.entries
                .iter()
                .any(|line| line.contains("PUSH + peer · beta"))
        );
        log.observe(&nodes, &after, &before);
        assert!(
            log.entries
                .iter()
                .any(|line| line.contains("ACTIVE + peer · beta"))
        );
        assert!(
            log.entries
                .iter()
                .any(|line| line.contains("PUSH − peer · beta"))
        );
    }
}
