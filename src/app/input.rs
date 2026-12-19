use crossterm::event::{
    Event,
    KeyCode::{self, *},
    KeyEvent, KeyModifiers,
};
use tui_input::backend::crossterm::EventHandler;

use super::*;

pub(crate) fn scroll_report(key: KeyCode, scroll: &mut (usize, u16)) {
    match key {
        Char('j') | Down => scroll.0 = scroll.0.saturating_add(1),
        Char('k') | Up => scroll.0 = scroll.0.saturating_sub(1),
        PageDown => scroll.0 = scroll.0.saturating_add(10),
        PageUp => scroll.0 = scroll.0.saturating_sub(10),
        Char('h') | Left => scroll.1 = scroll.1.saturating_sub(8),
        Char('l') | Right => scroll.1 = scroll.1.saturating_add(8),
        Home => *scroll = (0, 0),
        _ => (),
    }
}

impl App {
    pub fn paste(&mut self, text: &str) {
        let input = match &mut self.mode {
            Mode::Documents(dialog) => {
                if let Some(draft) = &mut dialog.draft
                    && let Err(e) = draft.editor.paste(text)
                {
                    self.notice = e.to_string();
                }
                return;
            }
            Mode::Studio(studio::Dialog::Edit(kind)) => {
                if let Err(e) = self.states[self.selected].drafts.edit(*kind).paste(text) {
                    self.notice = e.to_string();
                }
                return;
            }
            Mode::Advanced(advanced::Dialog::Search(kind)) => {
                if let Err(error) = self.states[self.selected].advanced.edit(*kind).paste(text) {
                    self.notice = error.to_string();
                }
                return;
            }
            Mode::Query(query::Dialog::Edit) => {
                if let Err(e) = self.current().query.active_editor().paste(text) {
                    self.notice = e.to_string();
                }
                return;
            }
            Mode::Transfer(dialog) => match dialog.as_mut() {
                transfer::Dialog::Edit(form) => form.active(),
                _ => return,
            },
            Mode::Lab(lab::Dialog::Form(form)) => form.active(),
            Mode::Lab(lab::Dialog::Map(map)) if map.timeline.filtering => &mut map.timeline.filter,
            Mode::Palette(palette) => &mut palette.input,
            Mode::Monitor(m) if matches!(m.page, monitor::Page::Filter) => &mut m.filter,
            Mode::Batch(batch::Dialog::Command(_, input)) => input,
            Mode::Operations(operations::Dialog::Security(form)) => {
                if form.review.is_none()
                    && let Err(error) = form.editor.paste(text)
                {
                    self.notice = error.to_string();
                }
                return;
            }
            Mode::Operations(operations::Dialog::Input(_, input)) => input,
            Mode::Query(query::Dialog::Save(input)) | Mode::Command(input, _) => input,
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
        if let Mode::Palette(palette) = &mut self.mode {
            palette.filter(self.panel, &self.states[self.selected]);
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> bool {
        self.notice.clear();
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == Char('c') {
            if matches!(self.mode, Mode::Extensions(extensions::Dialog::Running(_))) {
                self.extensions.cancel();
                return false;
            }
            if matches!(self.mode, Mode::Playground(_)) {
                return true;
            }
            return self.quit();
        }
        let mode = std::mem::replace(&mut self.mode, Mode::Browse);
        match mode {
            Mode::Browse if key.code == Char('p') && key.modifiers == KeyModifiers::CONTROL => {
                let mut palette = palette::Palette::default();
                palette.filter(self.panel, self.state());
                self.mode = Mode::Palette(palette);
            }
            Mode::Browse => return self.browse(key.code),
            Mode::Palette(palette) => return self.palette_key(palette, key),
            Mode::Monitor(m) => self.monitor_key(m, key),
            Mode::Playground(mut dialog) => {
                if !dialog.key(key.code) {
                    self.mode = Mode::Playground(dialog);
                }
            }
            Mode::Studio(dialog) => self.studio_key(dialog, key),
            Mode::Documents(dialog) => self.documents_key(dialog, key),
            Mode::History(dialog) => self.history_key(dialog, key.code),
            Mode::Batch(dialog) => self.batch_key(dialog, key),
            Mode::Query(dialog) => self.query_key(dialog, key),
            Mode::Advanced(dialog) => self.advanced_key(dialog, key),
            Mode::Transfer(dialog) => self.transfer_key(*dialog, key),
            Mode::Extensions(dialog) => self.extension_key(dialog, key.code),
            Mode::Lab(dialog) => self.lab_key(dialog, key),
            Mode::Operations(dialog) => self.operations_key(dialog, key),
            Mode::Explorer(dialog) => self.explorer_input(dialog, key),
            Mode::Help => (),
            Mode::Confirm(action) => match key.code {
                Char('y') => return self.confirm(action),
                Esc | Char('n') => {
                    if key.code == Esc
                        && let Confirm::Execute { input, .. } = action
                    {
                        self.mode = Mode::Command(input.into(), 0);
                    }
                }
                _ => {
                    let mut action = action;
                    if let Confirm::Execute { scroll, .. } = &mut action {
                        match key.code {
                            Down | Char('j') => *scroll = scroll.saturating_add(1),
                            Up | Char('k') => *scroll = scroll.saturating_sub(1),
                            Home => *scroll = 0,
                            _ => (),
                        }
                    }
                    self.mode = Mode::Confirm(action);
                }
            },
            Mode::Command(mut input, mut cursor) => {
                match key.code {
                    Esc => return false,
                    Enter => {
                        let text = input.value().trim();
                        match process::command_args(
                            self.node(),
                            self.state().identity.as_deref(),
                            text,
                        ) {
                            Ok(args) => {
                                self.mode = Mode::Confirm(Confirm::Execute {
                                    input: text.into(),
                                    args,
                                    scroll: 0,
                                });
                                return false;
                            }
                            Err(e) => self.notice = e.to_string(),
                        }
                    }
                    Up | Down => {
                        let mut history = self.state().history.iter().rev();
                        let next = if key.code == Up {
                            cursor + 1
                        } else {
                            cursor.saturating_sub(1)
                        };
                        if next == 0 {
                            input.reset();
                            cursor = 0;
                        } else if let Some(value) = history.nth(next - 1) {
                            input = value.as_str().into();
                            cursor = next;
                        }
                    }
                    _ => {
                        input.handle_event(&Event::Key(key));
                    }
                }
                self.mode = Mode::Command(input, cursor);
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
        if self.hub.running()
            || self
                .states
                .iter()
                .any(|s| s.running() || s.busy || s.advanced.transaction.is_some())
        {
            self.mode = Mode::Confirm(Confirm::Quit);
            false
        } else {
            true
        }
    }

    fn browse(&mut self, key: KeyCode) -> bool {
        let key = match key {
            Char(c) => match self.workspace.config.bindings.translate(c) {
                Some(key) => Char(key),
                None => return false,
            },
            key => key,
        };
        self.dispatch(key)
    }

    pub(super) fn browse_blocked(&self, key: KeyCode) -> Option<&'static str> {
        let state = self.state();
        let node = self.node();
        match key {
            F(12) if node.readonly => Some("Read-only profile · Query Studio disabled"),
            Char('s' | 'd')
                if self.panel == Panel::Nodes && state.advanced.transaction.is_some() =>
            {
                Some("Finish the transaction first · F12")
            }
            Char('I') if node.readonly => Some("Read-only profile · CLI operations disabled"),
            Char(':' | 'g') if node.readonly => {
                Some("Read-only profile · free-form commands and GraphQL disabled")
            }
            Char('s') if self.panel == Panel::Nodes && node.rootdir.is_none() => {
                Some("External node · set rootdir to manage a local process")
            }
            Char('s')
                if self.panel == Panel::Nodes
                    && !state.running()
                    && matches!(state.health, Some(Ok(_))) =>
            {
                Some("Already online · not started by LazyDefra")
            }
            Char('d') if self.panel == Panel::Nodes && (state.running() || state.busy) => {
                Some("Stop the node and wait for requests before removing")
            }
            Char('d') if self.panel == Panel::Nodes && self.states.len() == 1 => {
                Some("Keep at least one node")
            }
            Char('d')
                if self.panel == Panel::Nodes
                    && self
                        .workspace
                        .config
                        .groups
                        .values()
                        .any(|members| members.contains(&node.name)) =>
            {
                Some("Remove this profile from its groups in config first")
            }
            Char('s')
                if self.panel == Panel::Nodes
                    && !state.running()
                    && self.hub.address.is_none()
                    && node
                        .start_args
                        .iter()
                        .any(|arg| arg == crate::config::LOCAL_HUB) =>
            {
                Some("Start the workspace hub first · see Replication lab")
            }
            F(4 | 6 | 7 | 9 | 11 | 12)
            | Enter
            | Char(':' | 'g' | 'I' | 'v' | 'i' | 'e' | 'n' | 'p' | 'c' | '/')
                if state.busy =>
            {
                Some("Wait for the active request")
            }
            _ => None,
        }
    }

    pub(super) fn dispatch(&mut self, key: KeyCode) -> bool {
        if let Some(reason) = self.browse_blocked(key) {
            self.notice = reason.into();
            return false;
        }
        if self.explorer_key(key) {
            return false;
        }
        let focus = PANELS.iter().position(|&p| p == self.panel).unwrap();
        match key {
            Char('q') => return self.quit(),
            Char('?') => self.mode = Mode::Help,
            F(8) => self.open_monitor(),
            F(10) => match crate::playground::Dialog::new(
                crate::playground::STAR,
                &self.workspace.config.binary,
                true,
            ) {
                Ok(dialog) => self.mode = Mode::Playground(Box::new(dialog)),
                Err(e) => self.notice = e.to_string(),
            },
            F(9) => self.mode = Mode::Studio(studio::Dialog::Menu),
            F(7) => self.mode = Mode::Transfer(Box::new(transfer::Dialog::Menu)),
            F(11) => self.mode = Mode::Extensions(extensions::Dialog::Menu(0)),
            F(12) => self.mode = Mode::Advanced(advanced::Dialog::Menu),
            Char('W') => self.open_batch(),
            Char('P') => self.mode = Mode::Lab(lab::Dialog::Menu),
            Char('I') => self.mode = Mode::Operations(operations::Dialog::Menu),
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
            Char('d') if self.panel == Panel::Nodes => self.mode = Mode::Confirm(Confirm::Remove),
            Char('s') if self.panel == Panel::Nodes => {
                if self.state().running() {
                    self.mode = Mode::Confirm(Confirm::Stop);
                } else {
                    self.start();
                }
            }
            Char(':') => self.mode = Mode::Command(Input::default(), 0),
            Char('g') => self.open_query(),
            Char('x') if self.state().query.streaming() => self.cancel_subscription(),
            Enter | Char('v') => self.inspect(key == Char('v')),
            _ => (),
        }
        false
    }

    fn navigate(&mut self, step: isize) {
        self.move_selection(|i, len| i.saturating_add_signed(step).min(len.saturating_sub(1)));
    }

    pub fn select_row(&mut self, index: usize) {
        if self.panel == Panel::Detail {
            if let Some(ex) = &mut self.current().explorer
                && index < ex.page.rows.len()
            {
                ex.selected = index;
            }
        } else {
            self.move_selection(|_, len| index.min(len.saturating_sub(1)));
        }
    }

    fn move_selection(&mut self, move_to: impl Fn(usize, usize) -> usize) {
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
            Confirm::Execute { input, args, .. } => {
                let history = &mut self.current().history;
                if history.len() == 50 {
                    history.pop_front();
                }
                history.push_back(input);
                let binary = self.workspace.config.binary.clone();
                self.execute(
                    "CLI".into(),
                    async move { process::run(&binary, &args).await },
                );
            }
        }
        false
    }
}
