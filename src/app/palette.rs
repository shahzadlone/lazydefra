use super::*;
use crossterm::event::{
    Event,
    KeyCode::{self, *},
    KeyEvent,
};
use tui_input::backend::crossterm::EventHandler;

#[derive(Default)]
pub struct Palette {
    pub input: Input,
    pub selected: usize,
    matches: Vec<(usize, Action)>,
}

// Keys here are logical commands. Only the browse key is remappable; menu
// accelerators always stay literal. Never synthesize input into an editor.
#[derive(Clone, Copy)]
pub struct Action {
    pub label: &'static str,
    pub key: KeyCode,
    pub lab: Option<char>,
}

const fn action(key: KeyCode, label: &'static str) -> Action {
    Action {
        key,
        label,
        lab: None,
    }
}
const fn lab(key: char, label: &'static str) -> Action {
    Action {
        lab: Some(key),
        ..action(Char('P'), label)
    }
}

const ACTIONS: &[Action] = &[
    lab('t', "Replication: topology map and event timeline"),
    action(F(8), "Monitor: health, logs, metrics, diagnostics"),
    action(
        F(10),
        "Network Playground: disposable cluster and partitions",
    ),
    action(
        F(9),
        "Schema Studio: SDL, relationships, compare, migrations, indexes",
    ),
    action(
        F(7),
        "Import and export: CSV, JSON, fixtures, selection backup and restore",
    ),
    action(Char('g'), "GraphQL workspace"),
    action(
        F(12),
        "Advanced Query Studio: profile, compare plans, transactions, vector and BM25",
    ),
    action(F(11), "Extensions: read-only panels and custom commands"),
    action(Char(':'), "DefraDB client command"),
    action(Char('W'), "Workspace groups and batch actions"),
    action(
        Char('I'),
        "Security Studio: identity, ACP, permission matrix, encryption, storage and backups",
    ),
    action(Char('r'), "Refresh data"),
    action(Char('P'), "Replication lab"),
    lab('i', "Replication: inspect node status"),
    lab('m', "Replication: compare document heads"),
    lab('c', "Replication: connect peer"),
    lab('d', "Replication: disconnect peer"),
    lab('a', "Replication: add replicator"),
    lab('r', "Replication: remove replicator"),
    lab('s', "Replication: subscribe collection"),
    lab('u', "Replication: unsubscribe collection"),
    lab('+', "Replication: subscribe document"),
    lab('-', "Replication: unsubscribe document"),
    lab('y', "Replication: sync document"),
    lab('h', "Replication: start or stop local hub"),
    action(Char('a'), "Add node profile"),
    action(Char('x'), "Cancel subscription and edit draft"),
    action(Char('1'), "Focus nodes"),
    action(Char('2'), "Focus collections"),
    action(Char('3'), "Focus peers"),
    action(Char('4'), "Focus detail"),
    action(Char('5'), "Focus activity"),
    action(Char('?'), "Keyboard help"),
    action(Char('q'), "Quit LazyDefra"),
];

// Prefer contiguous phrases to scattered initials. Break ties in menu order.
fn score(label: &str, query: &str) -> Option<usize> {
    let mut rest = label.bytes().enumerate();
    let mut cost = 0;
    let mut next = 0;
    for c in query.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let (i, _) = rest.find(|(_, b)| b.eq_ignore_ascii_case(&c))?;
        cost += (i - next) * if next == 0 { 1 } else { 4 };
        next = i + 1;
    }
    Some(cost)
}

impl Palette {
    pub fn actions(&self) -> impl ExactSizeIterator<Item = Action> + '_ {
        self.matches.iter().map(|&(_, a)| a)
    }

    pub(super) fn filter(&mut self, panel: Panel, state: &State) {
        self.matches.clear();
        let mut offer = |item: Action| {
            if let Some(cost) = score(item.label, self.input.value()) {
                self.matches.push((cost, item));
            }
        };
        match panel {
            Panel::Nodes => {
                offer(action(Enter, "Show node overview"));
                offer(action(Char('s'), "Start or stop local node"));
                offer(action(Char('d'), "Forget node profile"));
            }
            Panel::Collections => {
                offer(action(Char('v'), "Browse documents"));
                offer(action(Enter, "Inspect collection schema"));
                offer(action(Char('i'), "Collection indexes"));
            }
            Panel::Peers => offer(action(Enter, "Inspect peer")),
            Panel::Activity => offer(action(Enter, "Inspect activity entry")),
            Panel::Detail => {
                if let Some(ex) = &state.explorer {
                    if matches!(ex.view, View::Rows) {
                        offer(action(Enter, "Open document"));
                        offer(action(Char('n'), "Next document page"));
                        offer(action(Char('p'), "Previous document page"));
                    }
                    if !matches!(ex.view, View::Report) {
                        offer(action(
                            F(4),
                            "Document Studio: fields, relations, create, update, delete",
                        ));
                        offer(action(Char('c'), "Document commits"));
                        offer(action(
                            F(6),
                            "Document Time Travel: DAG, compare, proof, restore",
                        ));
                    }
                    offer(action(Char('e'), "Edit document"));
                    offer(action(Char('/'), "Search documents"));
                    offer(action(Char('i'), "Collection indexes"));
                }
            }
        }
        for &item in ACTIONS {
            offer(item);
        }
        self.matches.sort_by_key(|&(cost, _)| cost);
        self.selected = 0;
    }
}

impl App {
    pub fn unavailable(&self, item: Action) -> Option<&'static str> {
        let state = self.state();
        if let Some(key) = item.lab {
            return self.lab_blocked(key);
        }
        if let Some(reason) = self.browse_blocked(item.key) {
            return Some(reason);
        }
        match item.key {
            Char('x') if !state.query.streaming() => Some("No active subscription"),
            Char('v' | 'i')
                if self.panel == Panel::Collections && state.collections.items.is_empty() =>
            {
                Some("Select a collection first")
            }
            Enter if self.panel == Panel::Activity && state.activity.is_empty() => {
                Some("No activity yet")
            }
            Enter
                if self.panel == Panel::Peers
                    && state.peers.items.is_empty()
                    && state.peers.error.is_none() =>
            {
                Some("No peer selected")
            }
            Enter
                if self.panel == Panel::Collections
                    && state.collections.items.is_empty()
                    && state.collections.error.is_none() =>
            {
                Some("No collection selected")
            }
            Char('e') if self.node().readonly => Some("Read-only profile · editing disabled"),
            Char('e') if !matches!(state.explorer.as_ref()?.view, View::Document(_)) => {
                Some("Open a document with Enter before editing")
            }
            Char('n') if !state.explorer.as_ref()?.page.more => Some("Last page"),
            Char('p') if state.explorer.as_ref()?.offset == 0 => Some("First page"),
            Enter | Char('c') | F(6)
                if self.panel == Panel::Detail && state.explorer.as_ref()?.id().is_none() =>
            {
                Some("No document selected")
            }
            _ => None,
        }
    }

    pub(super) fn palette_key(&mut self, mut palette: Palette, key: KeyEvent) -> bool {
        let last = palette.matches.len().saturating_sub(1);
        match key.code {
            Esc => return false,
            Enter => {
                if let Some(&(_, item)) = palette.matches.get(palette.selected)
                    && self.unavailable(item).is_none()
                {
                    if let Some(c) = item.lab {
                        self.lab_key(lab::Dialog::Menu, Char(c).into());
                        return false;
                    }
                    return self.dispatch(item.key);
                }
            }
            Up | BackTab => palette.selected = palette.selected.saturating_sub(1),
            Down | Tab => palette.selected = (palette.selected + 1).min(last),
            PageUp => palette.selected = palette.selected.saturating_sub(8),
            PageDown => palette.selected = (palette.selected + 8).min(last),
            _ => {
                if palette
                    .input
                    .handle_event(&Event::Key(key))
                    .is_some_and(|change| change.value)
                {
                    palette.filter(self.panel, self.state());
                }
            }
        }
        self.mode = Mode::Palette(palette);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn choose(app: &mut App, search: &str) {
        app.key(KeyEvent::new(Char('p'), KeyModifiers::CONTROL));
        app.paste(search);
        app.key(Enter.into());
    }

    #[test]
    fn read_only_and_confirmation_guards_survive_remapping() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("palette.toml");
        std::fs::write(
            &path,
            r#"
[bindings]
command = "g"
query = ":"
lab = "L"
[[nodes]]
name = "remote"
url = "http://localhost:9181"
readonly = true
[[nodes]]
name = "dev"
url = "http://localhost:9182"
"#,
        )?;
        let (tx, _rx) = mpsc::channel(1);
        let mut app = App::new(Workspace::load(path, false)?, None, tx)?;
        for search in [
            "gRqL",
            "client",
            "add repl",
            "security studio",
            "advanced query",
        ] {
            choose(&mut app, search);
            let Mode::Palette(palette) = &app.mode else {
                panic!("read-only action accepted")
            };
            let action = palette.actions().next().unwrap();
            assert!(app.unavailable(action).unwrap().starts_with("Read-only"));
            app.key(Esc.into());
        }
        app.selected = 1;
        choose(&mut app, "client");
        assert!(matches!(app.mode, Mode::Command(..)));
        app.paste("collection list");
        app.key(Enter.into());
        assert!(matches!(app.mode, Mode::Confirm(Confirm::Execute { .. })));
        app.key(Char('n').into());
        assert!(!app.state().busy);
        choose(&mut app, "repl add repl");
        assert!(matches!(app.mode, Mode::Lab(lab::Dialog::Form(_))));
        assert!(!app.state().busy);
        Ok(())
    }
}
