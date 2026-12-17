use super::*;
use crate::app::{PANELS, lab};
use crossterm::event::{
    KeyCode::{self, *},
    KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

// All main lists contain one-line items. Selection starts at offset zero on
// each draw and scrolls just enough to keep the selected item visible.
fn clicked(area: Rect, selected: usize, row: u16) -> Option<usize> {
    if row < area.y || row >= area.bottom() {
        return None;
    }
    Some((selected + 1).saturating_sub(area.height.into()) + usize::from(row - area.y))
}

pub fn mouse(app: &mut App, area: Rect, event: MouseEvent) {
    if area.width < 64 || area.height < 18 || !event.modifiers.is_empty() {
        return;
    }
    let direction = match event.kind {
        MouseEventKind::ScrollUp => Some(Up),
        MouseEventKind::ScrollDown => Some(Down),
        MouseEventKind::Down(MouseButton::Left) => None,
        _ => return,
    };
    let key = |app: &mut App, code: KeyCode| {
        app.key(KeyEvent::from(code));
    };
    let pos = Position::new(event.column, event.row);
    let [_, body, footer] = sections(area);
    match &mut app.mode {
        Mode::Palette(palette) => {
            if let Some(code) = direction {
                key(app, code);
                return;
            }
            let inner = modal_rect(body, 20).inner(Margin::new(2, 1));
            let rows = Rect::new(inner.x, inner.y + 2, inner.width, inner.height - 3);
            if rows.contains(pos)
                && let Some(index) = clicked(rows, palette.selected, pos.y)
                && index < palette.actions().len()
            {
                palette.selected = index;
            }
        }
        Mode::Lab(lab::Dialog::Map(_)) => {
            if let Some(code) = direction {
                key(app, code);
            }
        }
        Mode::Browse => {
            if footer.contains(pos) && direction.is_none() {
                app.key(KeyEvent::new(Char('p'), KeyModifiers::CONTROL));
                return;
            }
            let Some((panel, rect)) = PANELS
                .into_iter()
                .zip(panels(body))
                .find(|(_, rect)| rect.contains(pos))
            else {
                return;
            };
            app.panel = panel;
            app.notice.clear();
            if let Some(code) = direction {
                key(app, code);
                return;
            }
            let mut rows = rect.inner(Margin::new(1, 1));
            let state = app.state();
            let (selected, len) = match panel {
                Panel::Nodes => (app.selected, app.states.len()),
                Panel::Collections => (state.collections.index, state.collections.items.len()),
                Panel::Peers => (state.peers.index, state.peers.items.len()),
                Panel::Activity => (state.log_offset, state.activity.len()),
                Panel::Detail => {
                    let Some(ex) = &state.explorer else {
                        return;
                    };
                    if !matches!(ex.view, View::Rows) || state.busy {
                        return;
                    }
                    rows = rows.inner(Margin::new(0, 1));
                    (ex.selected, ex.page.rows.len())
                }
            };
            if rows.contains(pos)
                && let Some(index) = clicked(rows, selected, pos.y)
                && index < len
            {
                app.select_row(index);
            }
        }
        _ => (), // A click must never answer a confirmation or edit a draft.
    }
}
