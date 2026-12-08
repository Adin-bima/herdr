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
