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
