//! Files panel input: toggle, root sync, keys, mouse and its context menu.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use super::file_viewer::{is_text_file, FileViewer};
use super::files_panel::{
    mention_agents, relative_path, resolve_root, root_key, FileRowKind, FilesDrag, FilesFocus,
    FilesRoot, FILES_MAX_WIDTH, FILES_MIN_WIDTH, MIN_PANE_COLUMNS, VIEWER_MIN_WIDTH,
};
use super::*;

const VIEWER_WHEEL_LINES: isize = 3;
const NO_EDITOR_NOTICE: &str = "No editor found: set $EDITOR or install micro";
const BINARY_EDIT_NOTICE: &str = "Binary file: not opened in an editor";
/// Columns one resize key moves the panel edge.
const FILES_KEY_RESIZE_STEP: i16 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileMenuTarget {
    pub(super) path: PathBuf,
    pub(super) rel: String,
    pub(super) is_dir: bool,
    pub(super) openable: bool,
    /// Selected viewer lines, 0-based and inclusive.
    pub(super) lines: Option<(usize, usize)>,
    pub(super) workspace_id: Option<String>,
    /// Set once the "Mention to agent" submenu is open: (pane id, label).
    pub(super) agents: Option<Vec<(String, String)>>,
}

impl FileMenuTarget {
    pub(super) fn mention_text(&self) -> String {
        format!(
            "@{}{}",
            self.rel,
            super::file_viewer::lines_fragment(self.lines)
        )
    }
}

impl ClientShellState {
    /// Whether keys and text belong to the files panel.
    pub(super) fn files_input_active(&self) -> bool {
        self.files.open
            && self.overlay.is_none()
            && self.active_endpoint_id.is_local()
            && !self.mobile_layout_active()
            && match self.files.focus {
                Some(FilesFocus::Viewer) => self.files.viewer.is_some(),
                Some(_) => true,
                None => false,
            }
    }

    pub(super) fn toggle_files_panel(&mut self, outcome: &mut ClientShellInput) {
        self.set_files_open(!self.files.open, outcome);
    }

    pub(super) fn set_files_open(&mut self, open: bool, outcome: &mut ClientShellInput) {
        self.files.open = open;
        self.files.open_manual = true;
        self.files.drag = None;
        self.files.focus = open.then_some(FilesFocus::Tree);
        if open {
            self.sync_files_root();
        }
        self.files_layout_changed(outcome);
        self.persist_chrome_preferences(outcome);
    }

    fn files_layout_changed(&mut self, outcome: &mut ClientShellInput) {
        self.invalidate_pane_surface();
        outcome.repaint = true;
        outcome.resize = true;
    }

    /// Follows the focused space. Reads the filesystem only when the root
    /// candidate changed and the panel is open.
    pub(super) fn sync_files_root(&mut self) {
        if let Some(snapshot) = self.snapshot.as_deref() {
            self.files.note_focused_pane(snapshot);
        }
        self.sync_file_edit();
        // The editor pane is focused while it runs; keep the tree where it was.
        if !self.files.open || self.files.edit.is_some() {
            return;
        }
        let key = self
            .snapshot
            .as_deref()
            .filter(|_| self.active_endpoint_id.is_local())
            .and_then(root_key);
        if key == self.files.root_key {
            return;
        }
        let root = key.as_ref().map(|key| FilesRoot {
            path: resolve_root(key),
            workspace_id: key.workspace_id.clone(),
        });
        self.files.root_key = key;
        self.files.set_root(root);
    }

    /// Takes finished background search walks.
    pub(crate) fn tick_files(&mut self, now: std::time::Instant) -> bool {
        let root = self.files.root_path().map(Path::to_path_buf);
        self.files.search.poll(root.as_deref(), now)
    }

    pub(super) fn insert_files_text(&mut self, text: &str, outcome: &mut ClientShellInput) -> bool {
        if !self.files_input_active() || self.mode != ClientShellMode::Terminal {
            return false;
        }
        if self.files.focus == Some(FilesFocus::Search) && self.files.search.query.insert(text) {
            self.refresh_files_search();
        }
        outcome.repaint = true;
        true
    }

    fn refresh_files_search(&mut self) {
        let root = self.files.root_path().map(Path::to_path_buf);
        self.files
            .search
            .refresh(root.as_deref(), std::time::Instant::now());
    }

    /// Opens the viewed file in an editor pane split beside the focused pane.
    fn edit_viewed_file(&mut self, outcome: &mut ClientShellInput) {
        if self.files.edit.is_some() {
            return;
        }
        let Some(viewer) = self.files.viewer.as_mut() else {
            return;
        };
        // An unreadable file still opens: the editor reports or creates it.
        if is_text_file(&viewer.path).is_ok_and(|text| !text) {
            viewer.status = Some(BINARY_EDIT_NOTICE.into());
            return;
        }
        let Some(editor) = (self.files.editor)() else {
            viewer.status = Some(NO_EDITOR_NOTICE.into());
            return;
        };
        let path = std::path::absolute(&viewer.path).unwrap_or_else(|_| viewer.path.clone());
        let Some(pane_id) = self
            .snapshot
            .as_deref()
            .and_then(|snapshot| snapshot.focused_pane_id.clone())
        else {
            return;
        };
        let method =
            crate::api::schema::Method::PaneEditFile(crate::api::schema::PaneEditFileParams {
                pane_id,
                editor,
                path: path.display().to_string(),
                ratio: self.editor_split_ratio(),
            });
        if self.push_endpoint_method_with_kind(method, PendingEndpointKind::FileEdit, outcome) {
            self.files.edit = Some(Default::default());
        }
    }

    /// Share of the focused pane's width that leaves the editor about the
    /// viewer's width once the viewer is hidden. `None` when unknown.
    pub(super) fn editor_split_ratio(&self) -> Option<f32> {
        let viewer = self.files.hits.viewer.width;
        let pane = self
            .pane_surface
            .as_ref()?
            .panes
            .iter()
            .find(|pane| pane.focused)?
            .rect
            .width;
        if viewer == 0 || pane == 0 {
            return None;
        }
        Some(f32::from(pane) / f32::from(pane + viewer))
    }

    /// Records the editor pane from the endpoint's answer; a failed request
    /// ends the session with the viewer untouched.
    pub(super) fn complete_file_edit_request(
        &mut self,
        result: &Result<crate::api::schema::ResponseResult, ClientShellEndpointError>,
    ) {
        match result {
            Ok(crate::api::schema::ResponseResult::PaneInfo { pane }) => {
                if let Some(edit) = self.files.edit.as_mut() {
                    edit.pane_id = Some(pane.pane_id.clone());
                }
            }
            _ => self.files.edit = None,
        }
    }

    /// Hides the viewer while the editor pane is on screen and brings it back,
    /// reloaded from disk, once the pane is gone.
    fn sync_file_edit(&mut self) {
        let Some(pane_id) = self
            .files
            .edit
            .as_ref()
            .and_then(|edit| edit.pane_id.as_deref())
        else {
            return;
        };
        let present = self
            .snapshot
            .as_deref()
            .is_some_and(|snapshot| snapshot.panes.iter().any(|pane| pane.pane_id == pane_id));
        if present {
            if let Some(viewer) = self.files.viewer.take() {
                if let Some(edit) = self.files.edit.as_mut() {
                    edit.stashed = Some(viewer);
                }
                if self.files.focus == Some(FilesFocus::Viewer) {
                    self.files.focus = None;
                }
                self.invalidate_pane_surface();
            }
            return;
        }
        let Some(edit) = self.files.edit.take() else {
            return;
        };
        if let Some(mut viewer) = edit.stashed {
            viewer.reload();
            self.files.viewer = Some(viewer);
            self.files.focus = Some(FilesFocus::Viewer);
            self.invalidate_pane_surface();
        } else if let Some(viewer) = self.files.viewer.as_mut() {
            // The editor exited before a snapshot showed it.
            viewer.reload();
        }
    }

    fn open_file_viewer(&mut self, path: &Path, outcome: &mut ClientShellInput) {
        self.files.edit = None;
        let was_open = self.files.viewer.is_some();
        self.files.viewer = Some(FileViewer::load(path));
        self.files.focus = Some(FilesFocus::Viewer);
        if !was_open {
            self.files_layout_changed(outcome);
        }
        outcome.repaint = true;
    }

    fn close_file_viewer(&mut self, outcome: &mut ClientShellInput) {
        if self.files.viewer.take().is_some() {
            if self.files.focus == Some(FilesFocus::Viewer) {
                self.files.focus = Some(FilesFocus::Tree);
            }
            self.files_layout_changed(outcome);
        }
    }

    /// Opens a tree row: a directory toggles, a file opens in the viewer.
    fn activate_tree_row(&mut self, index: usize, outcome: &mut ClientShellInput) {
        let rows = self.files.rows();
        let Some(row) = rows.get(index) else {
            return;
        };
        self.files.selected = index;
        outcome.repaint = true;
        let FileRowKind::Entry {
            entry,
            expanded,
            looped,
        } = &row.kind
        else {
            return;
        };
        if entry.is_dir() {
            if *looped {
                return;
            }
            if *expanded {
                self.files.collapse(&entry.path);
            } else {
                self.files.expand(&entry.path);
            }
        } else if entry.openable() {
            let path = entry.path.clone();
            self.open_file_viewer(&path, outcome);
        }
    }

    /// Opens a search result: a file in the viewer, a directory in the tree.
    fn activate_search_result(&mut self, position: usize, outcome: &mut ClientShellInput) {
        let Some(root) = self.files.root_path().map(Path::to_path_buf) else {
            return;
        };
        let Some(entry) = self.files.search.result_entry(position).cloned() else {
            return;
        };
        let path = root.join(&entry.rel);
        outcome.repaint = true;
        if entry.is_dir {
            self.files.search.query.clear();
            self.refresh_files_search();
            self.files.reveal(&path);
            self.files.expand(&path);
            self.files.focus = Some(FilesFocus::Tree);
        } else {
            self.files.search.selected = position;
            self.open_file_viewer(&path, outcome);
        }
    }

    pub(super) fn route_files_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) {
        let (code, modifiers) = crate::config::normalize_key_combo((key.code, key.modifiers));
        outcome.repaint = true;
        if self.files.focus != Some(FilesFocus::Search) {
            if let Some(delta) = files_resize_key_delta(key, code, modifiers, self.mirrored) {
                self.resize_files_panel_by(delta, outcome);
                return;
            }
        }
        match self.files.focus {
            Some(FilesFocus::Search) => self.route_files_search_key(key, code, modifiers, outcome),
            Some(FilesFocus::Viewer) => self.route_files_viewer_key(code, modifiers, outcome),
            _ => self.route_files_tree_key(code, modifiers, outcome),
        }
    }

    fn route_files_search_key(
        &mut self,
        key: &crate::input::TerminalKey,
        code: KeyCode,
        modifiers: KeyModifiers,
        outcome: &mut ClientShellInput,
    ) {
        match code {
            KeyCode::Esc => {
                if self.files.search.active() {
                    self.files.search.query.clear();
                    self.refresh_files_search();
                } else {
                    self.files.focus = Some(FilesFocus::Tree);
                }
            }
            KeyCode::Tab if modifiers.is_empty() => self.files.focus = Some(FilesFocus::Tree),
            KeyCode::Enter if modifiers.is_empty() => {
                if self.files.search.active() {
                    let selected = self.files.search.selected;
                    self.activate_search_result(selected, outcome);
                } else {
                    self.files.focus = Some(FilesFocus::Tree);
                }
            }
            KeyCode::Up | KeyCode::Down if modifiers.is_empty() => {
                self.move_files_selection(if code == KeyCode::Up { -1 } else { 1 });
            }
            _ => {
                if self.files.search.query.handle_key(key) == Some(true) {
                    self.refresh_files_search();
                }
            }
        }
    }

    fn move_files_selection(&mut self, delta: isize) {
        if self.files.search.active() {
            let last = self.files.search.results.len().saturating_sub(1);
            self.files.search.selected = self
                .files
                .search
                .selected
                .saturating_add_signed(delta)
                .min(last);
        } else {
            let last = self.files.rows().len().saturating_sub(1);
            self.files.selected = self.files.selected.saturating_add_signed(delta).min(last);
        }
    }

    fn route_files_tree_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        outcome: &mut ClientShellInput,
    ) {
        if !modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return;
        }
        let page = self.files.hits.body.height.max(1) as isize;
        match code {
            KeyCode::Esc => {
                if self.files.search.active() {
                    self.files.search.query.clear();
                    self.refresh_files_search();
                } else {
                    self.files.focus = None;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_files_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_files_selection(1),
            KeyCode::PageUp => self.move_files_selection(-page),
            KeyCode::PageDown => self.move_files_selection(page),
            KeyCode::Home | KeyCode::Char('g') => self.move_files_selection(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => self.move_files_selection(isize::MAX / 2),
            KeyCode::Char('/') => self.files.focus = Some(FilesFocus::Search),
            KeyCode::Char('r') => self.files.refresh(),
            KeyCode::Char('m') => self.open_selected_files_menu(),
            KeyCode::Tab if self.files.viewer.is_some() => {
                self.files.focus = Some(FilesFocus::Viewer)
            }
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                if self.files.search.active() {
                    let selected = self.files.search.selected;
                    self.activate_search_result(selected, outcome);
                    return;
                }
                let index = self.files.selected;
                let expanded = self.files.rows().get(index).is_some_and(|row| {
                    matches!(row.kind, FileRowKind::Entry { expanded: true, .. })
                });
                if code == KeyCode::Right && expanded {
                    self.move_files_selection(1);
                } else if !(code != KeyCode::Enter && expanded) {
                    self.activate_tree_row(index, outcome);
                }
            }
            KeyCode::Left | KeyCode::Char('h') => {
                if self.files.search.active() {
                    return;
                }
                let rows = self.files.rows();
                let Some(row) = rows.get(self.files.selected) else {
                    return;
                };
                if let FileRowKind::Entry {
                    entry,
                    expanded: true,
                    ..
                } = &row.kind
                {
                    self.files.collapse(&entry.path.clone());
                } else if row.depth > 0 {
                    if let Some(parent) = rows[..self.files.selected]
                        .iter()
                        .rposition(|candidate| candidate.depth < row.depth)
                    {
                        self.files.selected = parent;
                    }
                }
            }
            _ => {}
        }
    }

    fn route_files_viewer_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        outcome: &mut ClientShellInput,
    ) {
        if let Some(viewer) = self.files.viewer.as_mut() {
            viewer.status = None;
        }
        if code == KeyCode::Char('e') && modifiers.is_empty() {
            self.edit_viewed_file(outcome);
            return;
        }
        if code == KeyCode::Esc || (code == KeyCode::Char('q') && modifiers.is_empty()) {
            let has_selection = self
                .files
                .viewer
                .as_ref()
                .is_some_and(|viewer| viewer.anchor.is_some());
            if has_selection && code == KeyCode::Esc {
                if let Some(viewer) = self.files.viewer.as_mut() {
                    viewer.anchor = None;
                }
            } else {
                self.close_file_viewer(outcome);
            }
            return;
        }
        if code == KeyCode::Tab {
            self.files.focus = Some(FilesFocus::Tree);
            return;
        }
        if code == KeyCode::Char('m') && modifiers.is_empty() {
            self.open_selected_files_menu();
            return;
        }
        let Some(viewer) = self.files.viewer.as_mut() else {
            return;
        };
        let extend = modifiers.contains(KeyModifiers::SHIFT);
        let page = viewer.view_rows.max(1) as isize;
        match code {
            KeyCode::Up | KeyCode::Char('k') => viewer.move_cursor(-1, extend),
            KeyCode::Down | KeyCode::Char('j') => viewer.move_cursor(1, extend),
            KeyCode::PageUp => viewer.move_cursor(-page, extend),
            KeyCode::PageDown => viewer.move_cursor(page, extend),
            KeyCode::Home | KeyCode::Char('g') => viewer.move_cursor(isize::MIN / 2, extend),
            KeyCode::End | KeyCode::Char('G') => viewer.move_cursor(isize::MAX / 2, extend),
            _ => {}
        }
    }

    /// Menu for the selected viewer lines, tree row or search result.
    fn open_selected_files_menu(&mut self) {
        let (x, y) = self
            .files
            .hits
            .rows
            .first()
            .map(|(rect, _)| (rect.x, rect.y))
            .unwrap_or((self.files.hits.panel.x, self.files.hits.panel.y));
        let target = if self.files.focus == Some(FilesFocus::Viewer) {
            self.viewer_menu_target()
        } else if self.files.search.active() {
            self.search_menu_target(self.files.search.selected)
        } else {
            self.tree_menu_target(self.files.selected)
        };
        if let Some(target) = target {
            self.open_files_context_menu(target, x, y);
        }
    }

    fn menu_target(
        &self,
        path: PathBuf,
        is_dir: bool,
        openable: bool,
        lines: Option<(usize, usize)>,
    ) -> FileMenuTarget {
        FileMenuTarget {
            rel: relative_path(self.files.root_path(), &path),
            path,
            is_dir,
            openable,
            lines,
            workspace_id: self
                .files
                .root
                .as_ref()
                .map(|root| root.workspace_id.clone()),
            agents: None,
        }
    }

    fn tree_menu_target(&self, index: usize) -> Option<FileMenuTarget> {
        let rows = self.files.rows();
        let entry = rows.get(index)?.entry()?;
        Some(self.menu_target(entry.path.clone(), entry.is_dir(), entry.openable(), None))
    }

    fn search_menu_target(&self, position: usize) -> Option<FileMenuTarget> {
        let entry = self.files.search.result_entry(position)?;
        let path = self.files.root_path()?.join(&entry.rel);
        Some(self.menu_target(path, entry.is_dir, !entry.is_dir, None))
    }

    fn viewer_menu_target(&self) -> Option<FileMenuTarget> {
        let viewer = self.files.viewer.as_ref()?;
        Some(self.menu_target(viewer.path.clone(), false, true, viewer.selection()))
    }

    pub(super) fn open_files_context_menu(&mut self, target: FileMenuTarget, x: u16, y: u16) {
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::File(Box::new(target)),
            x,
            y,
            highlighted: 0,
        }));
    }

    pub(super) fn activate_file_context_action(
        &mut self,
        mut target: FileMenuTarget,
        action: ClientContextMenuAction,
        position: (u16, u16),
        outcome: &mut ClientShellInput,
    ) {
        match action {
            ClientContextMenuAction::MentionToAgent => {
                let agents = match (self.snapshot.as_deref(), target.workspace_id.as_deref()) {
                    (Some(snapshot), Some(workspace_id)) => {
                        mention_agents(snapshot, workspace_id, &self.files.agent_mru)
                    }
                    _ => Vec::new(),
                };
                target.agents = Some(agents);
                self.open_files_context_menu(target, position.0, position.1);
            }
            ClientContextMenuAction::MentionAgent(index) => {
                let Some((pane_id, _)) = target
                    .agents
                    .as_ref()
                    .and_then(|agents| agents.get(index))
                    .cloned()
                else {
                    return;
                };
                self.mention_to_agent(&pane_id, target.mention_text(), outcome);
            }
            ClientContextMenuAction::CopyFilePath => {
                let text = target.path.display().to_string();
                self.push_clipboard_text(text, "Copied path", outcome);
            }
            ClientContextMenuAction::CopyRelativePath => {
                let text = target.rel.clone();
                self.push_clipboard_text(text, "Copied relative path", outcome);
            }
            ClientContextMenuAction::OpenInFileManager => {
                let dir = if target.is_dir {
                    target.path.clone()
                } else {
                    target
                        .path
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| target.path.clone())
                };
                outcome.actions.push(ClientShellAction::OpenLocalPath(dir));
            }
            ClientContextMenuAction::OpenWithDefaultApp if target.openable => {
                outcome
                    .actions
                    .push(ClientShellAction::OpenLocalPath(target.path));
            }
            _ => {}
        }
    }

    fn push_clipboard_text(&mut self, text: String, notice: &str, outcome: &mut ClientShellInput) {
        outcome
            .actions
            .push(ClientShellAction::ClipboardWriteWithNotice {
                notice: notice.to_owned(),
                bytes: text.into_bytes(),
            });
    }

    /// Pastes `text` into the agent pane without submitting it, then focuses it.
    pub(super) fn mention_to_agent(
        &mut self,
        pane_id: &str,
        text: String,
        outcome: &mut ClientShellInput,
    ) {
        super::push_target_event(
            ClientInputTarget::Pane(pane_id.to_owned()),
            ClientPaneInputEvent::Paste(text),
            outcome,
        );
        self.push_endpoint_method(
            crate::api::schema::Method::PaneFocus(crate::api::schema::PaneTarget {
                pane_id: pane_id.to_owned(),
            }),
            outcome,
        );
        self.files.focus = None;
        outcome.repaint = true;
    }

    /// Resize mode while the files panel has focus: h/l and the arrows move
    /// the panel's edge facing the panes; up/down do nothing. Returns true when consumed.
    pub(super) fn route_files_resize_mode_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) -> bool {
        if !self.files_input_active() {
            return false;
        }
        // The arrows move the edge facing the panes: left normally, right mirrored.
        let leftward = if self.mirrored {
            -FILES_KEY_RESIZE_STEP
        } else {
            FILES_KEY_RESIZE_STEP
        };
        match key.code {
            KeyCode::Char('h') | KeyCode::Left => self.resize_files_panel_by(leftward, outcome),
            KeyCode::Char('l') | KeyCode::Right => self.resize_files_panel_by(-leftward, outcome),
            _ => {}
        }
        true
    }

    /// Grows (positive) or shrinks the panel within the drag limits and
    /// saves the width like a finished drag.
    fn resize_files_panel_by(&mut self, delta: i16, outcome: &mut ClientShellInput) {
        let width = self
            .files
            .width
            .saturating_add_signed(delta)
            .clamp(FILES_MIN_WIDTH, FILES_MAX_WIDTH);
        outcome.repaint = true;
        if width != self.files.width {
            self.files.width = width;
            self.files.width_manual = true;
            self.files_layout_changed(outcome);
            self.persist_chrome_preferences(outcome);
        }
    }

    fn set_files_width_from_column(&mut self, column: u16, outcome: &mut ClientShellInput) {
        let panel = self.files.hits.panel;
        if panel.right() == 0 {
            return;
        }
        // Mirrored, the panel starts at the left edge and its border is on the right.
        let width = if self.mirrored {
            column.saturating_add(1).saturating_sub(panel.x)
        } else {
            panel.right().saturating_sub(column)
        }
        .clamp(FILES_MIN_WIDTH, FILES_MAX_WIDTH);
        if width != self.files.width {
            self.files.width = width;
            self.files.width_manual = true;
            self.files_layout_changed(outcome);
        }
    }

    /// Moves the viewer's edge facing the panes to `column`; the edge it
    /// shares with the files panel stays put.
    fn set_viewer_width_from_column(&mut self, column: u16, outcome: &mut ClientShellInput) {
        let Some((cols, rows)) = self.last_composed_size else {
            return;
        };
        let layout = self.layout(cols, rows);
        let viewer = layout.file_viewer;
        if viewer.is_empty() {
            return;
        }
        // Mirrored, the viewer starts at the panel's right edge and grows rightward.
        let width = if self.mirrored {
            column.saturating_add(1).saturating_sub(viewer.x)
        } else {
            viewer.right().saturating_sub(column)
        };
        let room = (viewer.width + layout.pane_surface.width).saturating_sub(MIN_PANE_COLUMNS);
        let width = width.clamp(VIEWER_MIN_WIDTH, room.max(VIEWER_MIN_WIDTH));
        if self.files.viewer_width != Some(width) {
            self.files.viewer_width = Some(width);
            self.files_layout_changed(outcome);
        }
    }

    fn viewer_line_at(&self, row: u16) -> Option<usize> {
        let viewer = self.files.viewer.as_ref()?;
        let body = self.files.hits.viewer_body;
        if body.height == 0 {
            return None;
        }
        let row = row.clamp(body.y, body.bottom().saturating_sub(1));
        let line = viewer.scroll + usize::from(row - body.y);
        (viewer.line_count() > 0).then(|| line.min(viewer.line_count() - 1))
    }

    /// Mouse on the files toggle, panel or viewer. Returns true when consumed.
    pub(super) fn handle_files_mouse(
        &mut self,
        mouse: MouseEvent,
        outcome: &mut ClientShellInput,
    ) -> bool {
        if !self.config.mouse_capture {
            return false;
        }
        let point = (mouse.column, mouse.row);
        if let Some(drag) = self.files.drag {
            match mouse.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    match drag {
                        FilesDrag::PanelWidth => {
                            self.set_files_width_from_column(mouse.column, outcome)
                        }
                        FilesDrag::ViewerWidth => {
                            self.set_viewer_width_from_column(mouse.column, outcome)
                        }
                        FilesDrag::ViewerLines => {
                            let body = self.files.hits.viewer_body;
                            if let Some(viewer) = self.files.viewer.as_mut() {
                                if mouse.row < body.y {
                                    viewer.scroll_by(-1);
                                } else if mouse.row >= body.bottom() {
                                    viewer.scroll_by(1);
                                }
                            }
                            if let Some(line) = self.viewer_line_at(mouse.row) {
                                if let Some(viewer) = self.files.viewer.as_mut() {
                                    viewer.extend_to(line);
                                }
                            }
                            outcome.repaint = true;
                        }
                    }
                    return true;
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.files.drag = None;
                    if matches!(drag, FilesDrag::PanelWidth | FilesDrag::ViewerWidth) {
                        self.persist_chrome_preferences(outcome);
                    }
                    outcome.repaint = true;
                    return true;
                }
                _ => {}
            }
        }
        let hits = &self.files.hits;
        let in_toggle = super::contains(hits.toggle, point);
        let in_panel = super::contains(hits.panel, point);
        let in_viewer = super::contains(hits.viewer, point);
        if !in_toggle && !in_panel && !in_viewer {
            if matches!(mouse.kind, MouseEventKind::Down(_)) && self.files.focus.is_some() {
                self.files.focus = None;
                outcome.repaint = true;
            }
            return false;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.files_left_down(mouse, outcome);
                true
            }
            MouseEventKind::Down(MouseButton::Right) => {
                self.files_right_down(mouse, outcome);
                true
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let delta = if mouse.kind == MouseEventKind::ScrollUp {
                    -1
                } else {
                    1
                };
                if in_viewer {
                    if let Some(viewer) = self.files.viewer.as_mut() {
                        viewer.scroll_by(delta * VIEWER_WHEEL_LINES);
                    }
                } else if in_panel {
                    if self.files.search.active() {
                        self.files.search.scroll =
                            self.files.search.scroll.saturating_add_signed(delta);
                    } else {
                        self.files.scroll = self.files.scroll.saturating_add_signed(delta);
                    }
                    // Keep the selection on screen so render does not scroll back.
                    let rows = usize::from(self.files.hits.body.height.max(1));
                    if self.files.search.active() {
                        let (scroll, selected) =
                            (self.files.search.scroll, self.files.search.selected);
                        self.files.search.selected = clamp_into(selected, scroll, rows);
                    } else {
                        let (scroll, selected) = (self.files.scroll, self.files.selected);
                        self.files.selected = clamp_into(selected, scroll, rows);
                    }
                }
                outcome.repaint = true;
                true
            }
            _ => true,
        }
    }

    fn files_left_down(&mut self, mouse: MouseEvent, outcome: &mut ClientShellInput) {
        let point = (mouse.column, mouse.row);
        outcome.repaint = true;
        if super::contains(self.files.hits.toggle, point) {
            self.toggle_files_panel(outcome);
            return;
        }
        if super::contains(self.files.hits.viewer_border, point) {
            self.files.drag = Some(FilesDrag::ViewerWidth);
            return;
        }
        if super::contains(self.files.hits.viewer, point) {
            self.files.focus = Some(FilesFocus::Viewer);
            if super::contains(self.files.hits.viewer_close, point) {
                self.close_file_viewer(outcome);
            } else if let Some(line) = super::contains(self.files.hits.viewer_body, point)
                .then(|| self.viewer_line_at(mouse.row))
                .flatten()
            {
                if let Some(viewer) = self.files.viewer.as_mut() {
                    if mouse.modifiers.contains(KeyModifiers::SHIFT) {
                        viewer.extend_to(line);
                    } else {
                        viewer.select_line(line);
                    }
                }
                self.files.drag = Some(FilesDrag::ViewerLines);
            }
            return;
        }
        if super::contains(self.files.hits.border, point) {
            self.files.drag = Some(FilesDrag::PanelWidth);
            return;
        }
        if super::contains(self.files.hits.close, point) {
            self.set_files_open(false, outcome);
            return;
        }
        if super::contains(self.files.hits.search, point) {
            self.files.focus = Some(FilesFocus::Search);
            return;
        }
        self.files.focus = Some(FilesFocus::Tree);
        let Some(index) = self.files_row_at(point) else {
            return;
        };
        if self.files.search.active() {
            self.activate_search_result(index, outcome);
        } else {
            self.activate_tree_row(index, outcome);
        }
    }

    fn files_row_at(&self, point: (u16, u16)) -> Option<usize> {
        self.files
            .hits
            .rows
            .iter()
            .find(|(rect, _)| super::contains(*rect, point))
            .map(|(_, index)| *index)
    }

    fn files_right_down(&mut self, mouse: MouseEvent, outcome: &mut ClientShellInput) {
        let point = (mouse.column, mouse.row);
        outcome.repaint = true;
        let target = if super::contains(self.files.hits.viewer_body, point) {
            self.files.focus = Some(FilesFocus::Viewer);
            let line = self.viewer_line_at(mouse.row);
            if let (Some(line), Some(viewer)) = (line, self.files.viewer.as_mut()) {
                let inside = viewer
                    .selection()
                    .is_some_and(|(start, end)| line >= start && line <= end);
                if !inside {
                    viewer.select_line(line);
                }
            }
            self.viewer_menu_target()
        } else if let Some(index) = self.files_row_at(point) {
            self.files.focus = Some(FilesFocus::Tree);
            if self.files.search.active() {
                self.files.search.selected = index;
                self.search_menu_target(index)
            } else {
                self.files.selected = index;
                self.tree_menu_target(index)
            }
        } else {
            None
        };
        if let Some(target) = target {
            self.open_files_context_menu(target, mouse.column, mouse.row);
        }
    }
}

fn clamp_into(selected: usize, scroll: usize, rows: usize) -> usize {
    selected.clamp(scroll, scroll + rows.saturating_sub(1))
}

/// `<` / `>` shrink and grow the panel; shift+left / shift+right move its
/// inner edge: the left edge normally (left grows, right shrinks), the right
/// edge when mirrored (right grows, left shrinks).
fn files_resize_key_delta(
    key: &crate::input::TerminalKey,
    code: KeyCode,
    modifiers: KeyModifiers,
    mirrored: bool,
) -> Option<i16> {
    let leftward = if mirrored {
        -FILES_KEY_RESIZE_STEP
    } else {
        FILES_KEY_RESIZE_STEP
    };
    if modifiers == KeyModifiers::SHIFT {
        match code {
            KeyCode::Left => return Some(leftward),
            KeyCode::Right => return Some(-leftward),
            _ => {}
        }
    }
    match crate::input::keybind_help_text_char(key)? {
        '<' => Some(-FILES_KEY_RESIZE_STEP),
        '>' => Some(FILES_KEY_RESIZE_STEP),
        _ => None,
    }
}
