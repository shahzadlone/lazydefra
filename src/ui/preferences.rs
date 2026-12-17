use super::*;
use crate::{app::palette::Palette, config::Theme};
use crossterm::event::KeyCode;

// Translate the completed frame so editor syntax, popup borders and the map
// share the same colors. Leave the terminal's palette untouched by default.
pub(super) fn apply(f: &mut Frame, theme: Theme) {
    use Color::*;
    if matches!(theme, Theme::Default) {
        return;
    }
    for cell in &mut f.buffer_mut().content {
        let badge = matches!(cell.bg, ACCENT | WARN);
        if matches!(theme, Theme::Mono) {
            if cell.bg != Reset {
                cell.modifier.insert(Modifier::REVERSED);
            }
            if matches!(cell.fg, ACCENT | WARN | BAD) {
                cell.modifier.insert(Modifier::BOLD);
            }
            cell.fg = Reset;
            cell.bg = Reset;
        } else {
            cell.bg = match cell.bg {
                ACCENT => Rgb(0, 75, 108),
                WARN => Rgb(139, 62, 0),
                Reset => Rgb(250, 251, 253),
                _ => Rgb(198, 225, 249),
            };
            cell.fg = match cell.fg {
                _ if badge => Rgb(255, 255, 255),
                ACCENT | LightBlue => Rgb(0, 76, 127),
                GOOD => Rgb(0, 95, 58),
                BAD => Rgb(159, 23, 35),
                WARN | LightYellow => Rgb(126, 58, 0),
                LightMagenta => Rgb(122, 37, 138),
                MUTED | Gray => Rgb(68, 82, 104),
                _ => Rgb(15, 29, 47),
            };
        }
    }
}

pub(super) fn palette(f: &mut Frame, app: &App, area: Rect, palette: &Palette) {
    let inner = modal(f, area, "Command palette · filter actions", 20);
    let [search, target, matches, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    let [prompt, input] =
        Layout::horizontal([Constraint::Length(2), Constraint::Fill(1)]).areas(search);
    f.render_widget("> ".fg(ACCENT), prompt);
    editor(f, input, &palette.input, true);
    f.render_widget(
        format!("{} · {}", app.node().name, app.node().url).fg(MUTED),
        target,
    );
    let rows = palette.actions().map(|item| {
        let shortcut = match item.key {
            KeyCode::Char(c) => {
                let key = app.workspace.config.bindings.key(c);
                if let Some(sub) = item.lab {
                    format!("{key} {sub}")
                } else {
                    key.to_string()
                }
            }
            KeyCode::Enter => "Enter".into(),
            KeyCode::F(n) => format!("F{n}"),
            _ => unreachable!(),
        };
        let disabled = app.unavailable(item).is_some();
        ListItem::new(Line::from(vec![
            format!("{shortcut:<7}").fg(ACCENT),
            if disabled {
                "× ".fg(WARN)
            } else {
                "  ".into()
            },
            if disabled {
                item.label.fg(MUTED)
            } else {
                item.label.into()
            },
        ]))
    });
    list(f, matches, Block::default(), rows, palette.selected);
    let hint = match palette.actions().nth(palette.selected) {
        None => "No matching actions · Backspace to revise".fg(WARN),
        Some(item) => match app.unavailable(item) {
            Some(reason) => reason.fg(WARN),
            None => "↑/↓ Select  Enter Open  Esc Back".fg(ACCENT),
        },
    };
    f.render_widget(hint, status);
}
