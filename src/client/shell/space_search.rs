use super::*;

/// Open sidebar search: the query typed after `/`.
pub(super) struct SpaceSearch {
    pub(super) query: TextEditor,
}

impl SpaceSearch {
    /// Lowercased query, `None` while it is empty.
    pub(super) fn filter(&self) -> Option<String> {
        let query = self.query.as_str();
        (!query.is_empty()).then(|| query.to_lowercase())
    }
}

/// Name a space row shows: a worktree child without a custom label shows its
/// branch.
pub(super) fn displayed_space_name(workspace: &ClientShellWorkspace, worktree_child: bool) -> &str {
    if worktree_child && !workspace.custom_label {
        workspace
            .branch
            .as_deref()
            .and_then(|branch| branch.strip_prefix("worktree/").or(Some(branch)))
            .unwrap_or(&workspace.label)
    } else {
        &workspace.label
    }
}

/// Case-insensitive substring match on a space's label, id, or the name its
/// row shows.
pub(super) fn space_matches(
    workspace: &ClientShellWorkspace,
    worktree_child: bool,
    query_lower: &str,
) -> bool {
    workspace.label.to_lowercase().contains(query_lower)
        || workspace.workspace_id.to_lowercase().contains(query_lower)
        || displayed_space_name(workspace, worktree_child)
            .to_lowercase()
            .contains(query_lower)
}

impl ClientShellState {
    /// Whether an open search would be drawn: only the expanded desktop
    /// sidebar in navigate mode shows it.
    pub(super) fn space_search_visible(&self) -> bool {
        self.mode == ClientShellMode::Navigate
            && !self.sidebar_collapsed
            && !self.mobile_layout_active()
    }

    /// Closes a search that can no longer be seen, so it cannot keep taking keys.
    pub(super) fn close_hidden_space_search(&mut self) {
        if self.space_search.is_some() && !self.space_search_visible() {
            self.space_search = None;
        }
    }

    /// Lowercased query, `None` when search is closed, empty or not visible.
    pub(super) fn space_filter(&self) -> Option<String> {
        if !self.space_search_visible() {
            return None;
        }
        self.space_search.as_ref()?.filter()
    }

    pub(super) fn open_space_search(&mut self, outcome: &mut ClientShellInput) {
        if self.sidebar_collapsed || self.mobile_layout_active() {
            return;
        }
        if self.mode != ClientShellMode::Navigate {
            self.pending_workspace_highlight = None;
            self.mode = ClientShellMode::Navigate;
            self.navigate_workspace_id = self.focused_navigation_target();
            self.reveal_navigation_workspace = true;
        }
        self.agent_search = None;
        self.space_search = Some(SpaceSearch {
            query: TextEditor::default(),
        });
        outcome.repaint = true;
    }

    /// Handles a key while search is open. Returns true when the key was consumed.
    pub(super) fn route_space_search_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) -> bool {
        self.close_hidden_space_search();
        if self.space_search.is_none() || self.config.keybinds.matches_prefix(key) {
            return false;
        }
        let (code, modifiers) = crate::config::normalize_key_combo((key.code, key.modifiers));
        if code == KeyCode::Esc || super::input::is_ctrl_bracket_key(key) {
            self.space_search = None;
            self.navigate_workspace_id = self.focused_navigation_target();
            self.reveal_navigation_workspace = true;
            outcome.repaint = true;
            return true;
        }
        if code == KeyCode::Enter && modifiers.is_empty() {
            self.space_search = None;
            self.accept_navigate_workspace(outcome);
            return true;
        }
        if modifiers.is_empty() && matches!(code, KeyCode::Up | KeyCode::Down) {
            self.move_navigate_workspace(if code == KeyCode::Up { -1 } else { 1 });
            outcome.repaint = true;
            return true;
        }
        let Some(search) = self.space_search.as_mut() else {
            return false;
        };
        // Keys the editor does not take (Tab, F-keys, chords) are swallowed so
        // they cannot reach navigate bindings while search is open.
        let Some(content_changed) = search.query.handle_key(key) else {
            return true;
        };
        if content_changed {
            self.navigate_workspace_id = None;
            self.move_navigate_workspace(1);
        }
        outcome.repaint = true;
        true
    }
}
