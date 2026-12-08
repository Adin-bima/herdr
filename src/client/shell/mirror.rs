//! Mirrored layout: the space sidebar on the right and the files panel with
//! its viewer on the left. The layout is computed as usual, then reflected.

use super::*;

impl ClientShellState {
    /// Flips the layout sides and remembers the choice like other chrome toggles.
    pub(super) fn toggle_mirror(&mut self, outcome: &mut ClientShellInput) {
        self.mirrored = !self.mirrored;
        self.mirrored_manual = true;
        self.invalidate_pane_surface();
        outcome.repaint = true;
        outcome.resize = true;
        self.persist_chrome_preferences(outcome);
    }
}

/// Reflects the desktop layout: sidebar, files panel, viewer and pane surface
/// swap sides; the tab bar and files toggle keep their order and only slide
/// left by the sidebar width. The mobile layout has no sides and is returned
/// unchanged.
pub(super) fn mirror_layout(mut layout: ClientShellLayout, cols: u16) -> ClientShellLayout {
    if !layout.mobile_header.is_empty() {
        return layout;
    }
    let shift = layout.sidebar.width;
    for rect in [
        &mut layout.sidebar,
        &mut layout.files_panel,
        &mut layout.file_viewer,
        &mut layout.pane_surface,
    ] {
        if !rect.is_empty() {
            rect.x = cols.saturating_sub(rect.x.saturating_add(rect.width));
        }
    }
    for rect in [&mut layout.tab_bar, &mut layout.files_toggle] {
        if !rect.is_empty() {
            rect.x = rect.x.saturating_sub(shift);
        }
    }
    layout
}

/// Which way `render_edge_moved` shifts the drawing by one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shift {
    /// Draw in place.
    None,
    /// The renderer draws its separator on the right edge; move it to the left.
    Right,
    /// The renderer draws its separator on the left edge; move it to the right.
    Left,
}

/// Runs `render` one column shifted into a scratch buffer, then copies the
/// result into `area` with the separator column moved to the opposite edge.
/// Content keeps the absolute columns it was drawn at, so hit rects the
/// renderer records for it stay valid; only hits on the separator column
/// need fixing by the caller.
pub(super) fn render_edge_moved<R>(
    buffer: &mut ratatui::buffer::Buffer,
    area: Rect,
    shift: Shift,
    render: impl FnOnce(&mut ratatui::buffer::Buffer, Rect) -> R,
) -> R {
    let shifted_x = match shift {
        Shift::None => None,
        Shift::Right => area.x.checked_add(1),
        Shift::Left => area.x.checked_sub(1),
    };
    let Some(shifted_x) = shifted_x.filter(|_| !area.is_empty()) else {
        return render(buffer, area);
    };
    let shifted = Rect::new(shifted_x, area.y, area.width, area.height);
    let mut scratch = ratatui::buffer::Buffer::empty(shifted);
    let result = render(&mut scratch, shifted);
    let (separator_from, separator_to) = if shift == Shift::Right {
        (shifted.right() - 1, area.x)
    } else {
        (shifted.x, area.right() - 1)
    };
    for y in area.y..area.bottom() {
        for x in shifted.x..shifted.right() {
            let target = if x == separator_from { separator_to } else { x };
            if let (Some(cell), Some(slot)) = (scratch.cell((x, y)), buffer.cell_mut((target, y))) {
                *slot = cell.clone();
            }
        }
    }
    result
}
