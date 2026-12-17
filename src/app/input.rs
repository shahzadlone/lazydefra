use crossterm::event::{
    Event,
    KeyCode::{self, *},
    KeyEvent, KeyModifiers,
};
use tui_input::backend::crossterm::EventHandler;

use super::*;

impl App {
    pub fn paste(&mut self, text: &str) {
        let input = match &mut self.mode {
            Mode::Edit(_, input, _) => input,
            Mode::Explorer(ExplorerMode::Search(input) | ExplorerMode::Patch(input)) => input,
            Mode::Add { fields, index, .. } => &mut fields[*index],
            _ => return,
        };
        if text.chars().any(char::is_control) || input.value().len() + text.len() > 8192 {
            self.notice = "Paste one line without control characters (8 KiB maximum)".into();
            return;
        }
        let cursor = input.cursor() + text.chars().count();
        let mut value = input.value().to_owned();
        let offset = value
            .char_indices()
            .nth(input.cursor())
            .map_or(value.len(), |(i, _)| i);
        value.insert_str(offset, text);
        *input = Input::new(value).with_cursor(cursor);
    }

    pub fn key(&mut self, key: KeyEvent) -> bool {
        self.notice.clear();
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == Char('c') {
            return self.quit();
        }
        let mode = std::mem::replace(&mut self.mode, Mode::Browse);
        match mode {
            Mode::Browse => return self.browse(key.code),
            Mode::Explorer(dialog) => self.explorer_input(dialog, key),
            Mode::Help => (),
            Mode::Confirm(action) => match key.code {
                Char('y') => return self.confirm(action),
                Esc if matches!(action, Confirm::Execute(..)) => {
                    if let Confirm::Execute(prompt, text) = action {
                        self.mode = Mode::Edit(prompt, text.into(), 0);
                    }
                }
                Esc | Char('n') => (),
                _ => self.mode = Mode::Confirm(action),
            },
            Mode::Edit(kind, mut input, mut cursor) => {
                match key.code {
                    Esc => return false,
                    Enter => {
                        let text = input.value().trim();
                        let valid = match kind {
                            Prompt::Command => process::command_args(self.node(), text).map(|_| ()),
                            Prompt::Graphql => (!text.is_empty())
                                .then_some(())
                                .context("Enter a GraphQL operation"),
                        };
                        match valid {
                            Ok(()) => {
                                self.mode = Mode::Confirm(Confirm::Execute(kind, text.into()));
                                return false;
                            }
                            Err(e) => self.notice = e.to_string(),
                        }
                    }
                    Up | Down => {
                        let mut history = self
                            .state()
                            .history
                            .iter()
                            .rev()
                            .filter(|(k, _)| *k == kind);
                        let next = if key.code == Up {
                            cursor + 1
                        } else {
                            cursor.saturating_sub(1)
                        };
                        if next == 0 {
                            input.reset();
                            cursor = 0;
                        } else if let Some((_, value)) = history.nth(next - 1) {
                            input = value.as_str().into();
                            cursor = next;
                        }
                    }
                    _ => {
                        input.handle_event(&Event::Key(key));
                    }
                }
                self.mode = Mode::Edit(kind, input, cursor);
            }
            Mode::Add {
                mut fields,
                mut index,
                mut readonly,
            } => {
                match key.code {
                    Esc => return false,
                    Tab | Down => index = (index + 1) % 3,
                    Up | BackTab => index = (index + 2) % 3,
                    F(2) => readonly = !readonly,
                    Enter => match self.workspace.add(
                        fields[0].value(),
                        fields[1].value(),
                        fields[2].value(),
                        readonly,
                    ) {
                        Ok(()) => {
                            self.states.push(State {
                                id: self.next_id,
                                ..State::default()
                            });
                            self.next_id += 1;
                            self.selected = self.states.len() - 1;
                            self.panel = Panel::Nodes;
                            self.probe();
                            self.refresh();
                            return false;
                        }
                        Err(e) => self.notice = e.to_string(),
                    },
                    _ => {
                        fields[index].handle_event(&Event::Key(key));
                    }
                }
                self.mode = Mode::Add {
                    fields,
                    index,
                    readonly,
                };
            }
        }
        false
    }

    fn quit(&mut self) -> bool {
        if self.states.iter().any(|s| s.running() || s.busy) {
            self.mode = Mode::Confirm(Confirm::Quit);
            false
        } else {
            true
        }
    }

    fn browse(&mut self, key: KeyCode) -> bool {
        if self.explorer_key(key) {
            return false;
        }
        let focus = PANELS.iter().position(|&p| p == self.panel).unwrap();
        match key {
            Char('q') => return self.quit(),
            Char('?') => self.mode = Mode::Help,
            Char(c @ '1'..='5') => self.panel = PANELS[c as usize - '1' as usize],
            Tab => self.panel = PANELS[(focus + 1) % PANELS.len()],
            BackTab => self.panel = PANELS[(focus + PANELS.len() - 1) % PANELS.len()],
            Esc => self.panel = Panel::Nodes,
            Char('j') | Down => self.navigate(1),
            Char('k') | Up => self.navigate(-1),
            PageDown => self.navigate(10),
            PageUp => self.navigate(-10),
            Char('l') | Right => self.current().scroll.1 = self.state().scroll.1.saturating_add(8),
            Char('h') | Left => self.current().scroll.1 = self.state().scroll.1.saturating_sub(8),
            Home => self.current().scroll = (0, 0),
            Char('r') => {
                self.probe();
                self.refresh();
            }
            Char('a') => {
                self.mode = Mode::Add {
                    fields: Default::default(),
                    index: 0,
                    readonly: false,
                }
            }
            Char('d') if self.panel == Panel::Nodes => {
                if self.state().running() || self.state().busy {
                    self.notice = "Stop the node and wait for requests before removing".into();
                } else if self.states.len() == 1 {
                    self.notice = "Keep at least one node".into();
                } else {
                    self.mode = Mode::Confirm(Confirm::Remove);
                }
            }
            Char('s') if self.panel == Panel::Nodes => {
                if self.node().rootdir.is_none() {
                    self.notice = "External node · set rootdir to manage a local process".into();
                } else if self.state().running() {
                    self.mode = Mode::Confirm(Confirm::Stop);
                } else if matches!(self.state().health, Some(Ok(_))) {
                    self.notice = "Already online · not started by LazyDefra".into();
                } else {
                    self.start();
                }
            }
            Char(':') | Char('g') => {
                if self.node().readonly {
                    self.notice =
                        "Read-only profile · free-form commands and GraphQL disabled".into();
                } else if self.state().busy {
                    self.notice = "Wait for the active request".into();
                } else {
                    let prompt = if key == Char(':') {
                        Prompt::Command
                    } else {
                        Prompt::Graphql
                    };
                    self.mode = Mode::Edit(prompt, Input::default(), 0);
                }
            }
            Enter | Char('v') => self.inspect(key == Char('v')),
            _ => (),
        }
        false
    }

    fn navigate(&mut self, step: isize) {
        let move_to =
            |i: usize, len: usize| i.saturating_add_signed(step).min(len.saturating_sub(1));
        match self.panel {
            Panel::Nodes => {
                let next = move_to(self.selected, self.states.len());
                if next != self.selected {
                    self.selected = next;
                    self.refresh();
                }
            }
            Panel::Collections | Panel::Peers => {
                let list = if self.panel == Panel::Collections {
                    &mut self.current().collections
                } else {
                    &mut self.current().peers
                };
                list.index = move_to(list.index, list.items.len());
            }
            Panel::Activity => {
                self.current().log_offset =
                    move_to(self.state().log_offset, self.state().activity.len())
            }
            Panel::Detail => {
                let s = self.current();
                s.scroll.0 = move_to(s.scroll.0 as usize, s.output.lines().count())
                    .min(u16::MAX.into()) as u16;
            }
        }
    }

    fn inspect(&mut self, preview: bool) {
        if self.state().busy {
            self.notice = "Wait for the active request".into();
            return;
        }
        let state = self.state();
        match self.panel {
            Panel::Nodes => self.current().show(String::new(), String::new()),
            Panel::Collections | Panel::Peers => {
                let list = if self.panel == Panel::Collections {
                    &state.collections
                } else {
                    &state.peers
                };
                if let Some(item) = list.items.get(list.index) {
                    if self.panel == Panel::Collections {
                        let name = item.name.clone();
                        if preview {
                            self.current().explorer = None;
                            self.open_page(name, 0, String::new());
                        } else {
                            let (client, node) = (self.client.clone(), self.node().clone());
                            self.execute(format!("Schema · {name}"), async move {
                                api::inspect_collection(&client, &node, &name).await
                            });
                        }
                        return;
                    }
                    let (title, text) = (item.name.clone(), item.detail.clone());
                    self.current().show(title, text);
                } else if let Some(e) = &list.error {
                    let text = e.clone();
                    self.current().show("Request failed".into(), text);
                } else {
                    return;
                }
            }
            Panel::Activity => {
                if let Some(line) = state.activity.iter().rev().nth(state.log_offset) {
                    let text = line.clone();
                    self.current().show("Activity".into(), text);
                }
            }
            Panel::Detail => return,
        }
        self.panel = Panel::Detail;
    }

    fn confirm(&mut self, action: Confirm) -> bool {
        match action {
            Confirm::Quit => return true,
            Confirm::Remove => match self.workspace.remove(self.selected) {
                Ok(()) => {
                    self.states.remove(self.selected);
                    self.selected = self.selected.min(self.states.len() - 1);
                    self.refresh();
                }
                Err(e) => self.notice = e.to_string(),
            },
            Confirm::Stop => {
                if let Some(stop) = self.current().child.as_mut().and_then(|c| c.stop.take()) {
                    let _ = stop.send(());
                    self.current().log("Stopping…".into());
                }
            }
            Confirm::Execute(kind, text) => {
                let node = self.node().clone();
                let history = &mut self.current().history;
                if history.len() == 50 {
                    history.pop_front();
                }
                history.push_back((kind, text.clone()));
                match kind {
                    Prompt::Command => {
                        let binary = self.workspace.config.binary.clone();
                        self.execute("CLI".into(), async move {
                            let args = process::command_args(&node, &text)?;
                            process::run(&binary, &args).await
                        });
                    }
                    Prompt::Graphql => {
                        let client = self.client.clone();
                        self.execute("GraphQL".into(), async move {
                            api::graphql(&client, &node, &text).await
                        });
                    }
                }
            }
        }
        false
    }
}
