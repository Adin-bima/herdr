use super::*;
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};

fn prefs_path(tag: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("herdr-mirror-{tag}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

fn toggle(state: &mut ClientShellState) -> ClientShellInput {
    let mut outcome = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::ToggleMirror),
        &mut outcome,
    );
    outcome
}

#[test]
fn toggle_mirror_flips_and_persists() {
    let path = prefs_path("toggle");
    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = ClientShellState::new(config);
    assert!(!state.mirrored);

    let outcome = toggle(&mut state);
    assert!(outcome.resize && outcome.repaint);
    assert!(state.mirrored);
    let saved = super::super::preferences::load(&path).expect("saved");
    assert_eq!(saved.mirrored, Some(true));

    toggle(&mut state);
    assert!(!state.mirrored);
    let saved = super::super::preferences::load(&path).expect("saved");
    assert_eq!(saved.mirrored, Some(false));
    std::fs::remove_file(path).expect("remove preferences");
}

fn files_open_state(mirrored: bool) -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state.files.open = true;
    state.mirrored = mirrored;
    state
}

/// Desktop layout with the files panel and the viewer both open.
fn viewer_layout(state: &ClientShellState, cols: u16, rows: u16) -> ClientShellLayout {
    let layout = super::super::files_panel::carve_files_columns(
        state.config.layout(
            cols,
            rows,
            state.sidebar_collapsed,
            1,
            state.sidebar_width,
            1,
        ),
        Some(state.files.width),
        true,
        None,
    );
    super::super::mirror::mirror_layout(layout, cols)
}

#[test]
fn default_layout_is_unchanged() {
    let state = files_open_state(false);
    let layout = state.layout(160, 40);
    assert_eq!(layout.sidebar.x, 0);
    assert_eq!(layout.files_panel.right(), 160);
    assert_eq!(layout.pane_surface.x, layout.sidebar.right());
    assert_eq!(layout.files_toggle.right(), 160);
}

#[test]
fn mirrored_layout_puts_files_left_and_sidebar_right() {
    let plain = files_open_state(false);
    let mirrored = files_open_state(true);
    let before = plain.layout(160, 40);
    let after = mirrored.layout(160, 40);
    assert_eq!(after.files_panel.x, 0);
    assert_eq!(after.pane_surface.x, after.files_panel.right());
    assert_eq!(after.pane_surface.right(), after.sidebar.x);
    assert_eq!(after.sidebar.right(), 160);
    assert_eq!(after.tab_bar.x, 0);
    assert_eq!(after.tab_bar.width, before.tab_bar.width);
    assert_eq!(after.files_toggle.right(), after.sidebar.x);
    assert_eq!(after.files_toggle.x, after.tab_bar.right());
    for (left, right) in [
        (before.sidebar, after.sidebar),
        (before.files_panel, after.files_panel),
        (before.pane_surface, after.pane_surface),
        (before.tab_bar, after.tab_bar),
    ] {
        assert_eq!(
            (left.y, left.width, left.height),
            (right.y, right.width, right.height)
        );
    }

    let with_viewer = viewer_layout(&mirrored, 160, 40);
    assert!(!with_viewer.file_viewer.is_empty());
    assert_eq!(with_viewer.files_panel.x, 0);
    assert_eq!(with_viewer.file_viewer.x, with_viewer.files_panel.right());
    assert_eq!(with_viewer.pane_surface.x, with_viewer.file_viewer.right());
    assert_eq!(with_viewer.pane_surface.right(), with_viewer.sidebar.x);
}

#[test]
fn mirrored_hidden_sidebar_and_mobile() {
    let mut state = files_open_state(true);
    state.config.sidebar_collapsed_mode = crate::config::SidebarCollapsedModeConfig::Hidden;
    state.sidebar_collapsed = true;
    let hidden = state.layout(160, 40);
    assert!(hidden.sidebar.is_empty());
    assert_eq!(hidden.files_panel.x, 0);
    assert_eq!(hidden.pane_surface.x, hidden.files_panel.right());
    assert_eq!(hidden.pane_surface.right(), 160);

    let mobile_mirrored = files_open_state(true).layout(60, 40);
    let mobile_plain = files_open_state(false).layout(60, 40);
    assert!(!mobile_mirrored.mobile_header.is_empty());
    assert_eq!(mobile_mirrored.pane_surface, mobile_plain.pane_surface);
    assert_eq!(mobile_mirrored.mobile_header, mobile_plain.mobile_header);
    assert_eq!(mobile_mirrored.files_panel, mobile_plain.files_panel);
}

#[test]
fn mirrored_surface_size_matches() {
    assert_eq!(
        files_open_state(true).surface_size(160, 40),
        files_open_state(false).surface_size(160, 40)
    );
}

/// A scratch folder with `main.rs`, removed on drop.
struct TempFolder(std::path::PathBuf);

impl TempFolder {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("herdr-mirror-tree-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp folder");
        let lines = (1..=30)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(path.join("main.rs"), lines).expect("write file");
        Self(path.canonicalize().expect("canonical folder"))
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key(code: KeyCode) -> RawInputEvent {
    RawInputEvent::Key(crate::input::TerminalKey::new(code, KeyModifiers::NONE))
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> RawInputEvent {
    RawInputEvent::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::empty(),
    })
}

/// Mirrored shell with the files panel open on `folder` and `main.rs` in the viewer.
fn mirrored_viewer_state(folder: &TempFolder) -> ClientShellState {
    viewer_state(
        folder,
        true,
        ClientShellConfig::from_config(&Config::default()),
    )
}

/// Shell with the files panel open on `folder` and `main.rs` in the viewer.
fn viewer_state(
    folder: &TempFolder,
    mirrored: bool,
    config: ClientShellConfig,
) -> ClientShellState {
    let mut projected = snapshot();
    let cwd = folder.0.display().to_string();
    projected.workspaces[0].new_workspace_cwd = cwd.clone();
    projected.panes[0].cwd = Some(cwd.clone());
    projected.panes[0].foreground_cwd = Some(cwd);
    let mut state = ClientShellState::new(config);
    state.mirrored = mirrored;
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    let mut outcome = ClientShellInput::default();
    state.set_files_open(true, &mut outcome);
    state.files.selected = state
        .files
        .rows()
        .iter()
        .position(|row| row.entry().is_some_and(|entry| entry.name == "main.rs"))
        .expect("main.rs row");
    state.handle_raw_events(vec![key(KeyCode::Enter)]);
    assert!(state.files.viewer.is_some(), "viewer open");
    state.set_pane_surface(surface());
    state
}

fn column(frame: &FrameData, x: u16, rows: std::ops::Range<u16>) -> Vec<String> {
    let lines = frame_rows(frame);
    rows.map(|y| {
        lines[usize::from(y)]
            .chars()
            .nth(usize::from(x))
            .map(String::from)
            .unwrap_or_default()
    })
    .collect()
}

#[test]
fn mirrored_frame_draws_separators_on_inner_edges() {
    let folder = TempFolder::new("frame");
    let mut state = mirrored_viewer_state(&folder);
    let frame = state.compose(160, 40).expect("frame");
    let layout = state.layout(160, 40);
    assert!(!layout.file_viewer.is_empty());
    let sidebar = layout.sidebar;
    assert_eq!(sidebar.right(), 160);
    assert!(column(&frame, sidebar.x, 0..40)
        .iter()
        .all(|cell| cell == "│"));
    assert!(column(&frame, sidebar.right() - 1, 0..40)
        .iter()
        .any(|cell| cell != "│"));
    assert_eq!(state.hits.sidebar_divider.x, sidebar.x);
    let spaces = cell_symbol_position(&frame, sidebar, "spaces");
    assert!(spaces.0 > sidebar.x);

    let panel = layout.files_panel;
    assert_eq!(state.files.hits.border.x, panel.right() - 1);
    assert!(column(&frame, panel.right() - 1, panel.y..panel.bottom())
        .iter()
        .all(|cell| cell == "│"));
    assert!(cell_symbol_position(&frame, panel, "Files").0 < panel.right() - 1);

    let viewer = layout.file_viewer;
    assert!(
        column(&frame, viewer.right() - 1, viewer.y..viewer.bottom())
            .iter()
            .all(|cell| cell == "│")
    );
    assert!(column(&frame, viewer.x, viewer.y..viewer.bottom())
        .iter()
        .any(|cell| cell != "│"));
    let body = state.files.hits.viewer_body;
    assert!(body.x >= viewer.x && body.right() < viewer.right());
}

#[test]
fn mirrored_sidebar_hits_stay_inside_sidebar() {
    let mut state = files_open_state(true);
    state.compose(160, 40).expect("frame");
    let sidebar = state.layout(160, 40).sidebar;
    let inside = |rect: Rect| rect.x >= sidebar.x && rect.right() <= sidebar.right();
    assert!(!state.hits.workspaces.is_empty());
    assert!(state.hits.workspaces.iter().all(|hit| inside(hit.rect)));
    assert!(inside(state.hits.space_search));
    assert!(state.hits.space_search.x > sidebar.x);
    assert_eq!(state.hits.sidebar_divider.x, sidebar.x);

    let mut outcome = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::ToggleSidebar),
        &mut outcome,
    );
    state.set_pane_surface(surface());
    let frame = state.compose(160, 40).expect("collapsed frame");
    let strip = state.layout(160, 40).sidebar;
    assert_eq!(strip.right(), 160);
    assert_eq!(strip.width, 4);
    assert!(column(&frame, strip.x, 0..40)
        .iter()
        .all(|cell| cell == "│"));
    let in_strip = |rect: Rect| rect.x > strip.x && rect.right() <= strip.right();
    assert!(in_strip(state.hits.session_switcher));
    assert!(state.hits.workspaces.iter().all(|hit| in_strip(hit.rect)));
}

#[test]
fn mirrored_viewer_selection_and_mention_work() {
    let folder = TempFolder::new("viewer");
    let mut state = mirrored_viewer_state(&folder);
    state.compose(160, 40).expect("frame");
    let body = state.files.hits.viewer_body;
    assert!(!body.is_empty());
    let x = body.x + 4;
    state.handle_raw_events(vec![
        mouse(MouseEventKind::Down(MouseButton::Left), x, body.y + 12),
        mouse(MouseEventKind::Drag(MouseButton::Left), x, body.y + 13),
        mouse(MouseEventKind::Up(MouseButton::Left), x, body.y + 13),
    ]);
    assert_eq!(
        state
            .files
            .viewer
            .as_ref()
            .and_then(|viewer| viewer.selection()),
        Some((12, 13))
    );
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Down(MouseButton::Right),
        x,
        body.y + 12,
    )]);
    let Some(ClientShellOverlay::ContextMenu(menu)) = state.overlay.as_ref() else {
        panic!("files context menu");
    };
    assert_eq!(menu.items()[0].label.to_string(), "Mention to agent ▸");
}

#[test]
fn mirrored_sidebar_divider_drag_resizes() {
    let mut state = files_open_state(true);
    state.files.open = false;
    state.compose(106, 30).expect("frame");
    let divider = state.hits.sidebar_divider;
    assert_eq!(divider.x, state.layout(106, 30).sidebar.x);
    state.handle_raw_events(vec![
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            divider.x,
            divider.y + 2,
        ),
        mouse(
            MouseEventKind::Drag(MouseButton::Left),
            106 - 32,
            divider.y + 2,
        ),
    ]);
    assert_eq!(state.sidebar_width, 32);
    state.set_pane_surface(surface());
    state.compose(106, 30).expect("resized frame");
    assert_eq!(state.hits.sidebar_divider.x, 106 - 32);
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Up(MouseButton::Left),
        106 - 32,
        divider.y + 2,
    )]);
    assert!(state.chrome_drag.is_none());
}

#[test]
fn mirrored_files_border_drag_resizes() {
    let mut state = files_open_state(true);
    state.compose(160, 40).expect("frame");
    let start = state.files.width;
    let border = state.files.hits.border;
    assert_eq!(border.x, start - 1);
    state.handle_raw_events(vec![
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            border.x,
            border.y + 3,
        ),
        mouse(
            MouseEventKind::Drag(MouseButton::Left),
            border.x + 8,
            border.y + 3,
        ),
        mouse(
            MouseEventKind::Up(MouseButton::Left),
            border.x + 8,
            border.y + 3,
        ),
    ]);
    assert_eq!(state.files.width, start + 8);
}

#[test]
fn mirrored_keyboard_resize_moves_the_right_edge() {
    let mut state = files_open_state(true);
    state.files.focus = Some(super::super::files_panel::FilesFocus::Tree);
    state.compose(160, 40).expect("frame");
    let start = state.files.width;
    let shift =
        |code| RawInputEvent::Key(crate::input::TerminalKey::new(code, KeyModifiers::SHIFT));
    state.handle_raw_events(vec![shift(KeyCode::Right)]);
    assert_eq!(state.files.width, start + 2);
    state.handle_raw_events(vec![shift(KeyCode::Left), shift(KeyCode::Left)]);
    assert_eq!(state.files.width, start - 2);
    state.handle_raw_events(vec![RawInputEvent::Key(crate::input::TerminalKey::new(
        KeyCode::Char('>'),
        KeyModifiers::SHIFT,
    ))]);
    assert_eq!(state.files.width, start);

    assert!(state.handle_input_bytes(&[0x02]).actions.is_empty());
    assert!(state.handle_input_bytes(b"r").actions.is_empty());
    assert_eq!(state.mode, ClientShellMode::Resize);
    state.handle_input_bytes(b"l");
    assert_eq!(state.files.width, start + 2);
    state.handle_input_bytes(b"h");
    state.handle_input_bytes(b"h");
    assert_eq!(state.files.width, start - 2);
}

#[test]
fn mirrored_sidebar_divider_drag_resizes_with_files_and_viewer_open() {
    let folder = TempFolder::new("mirror-sidebar-drag-viewer");
    let mut state = mirrored_viewer_state(&folder);
    state.compose(160, 40).expect("frame");
    let divider = state.hits.sidebar_divider;
    assert_eq!(divider.x, state.layout(160, 40).sidebar.x);
    state.handle_raw_events(vec![
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            divider.x,
            divider.y + 2,
        ),
        mouse(
            MouseEventKind::Drag(MouseButton::Left),
            160 - 32,
            divider.y + 2,
        ),
        mouse(
            MouseEventKind::Up(MouseButton::Left),
            160 - 32,
            divider.y + 2,
        ),
    ]);
    assert_eq!(state.sidebar_width, 32);
}

#[test]
fn mirrored_files_border_drag_resizes_with_viewer_open() {
    let folder = TempFolder::new("mirror-files-drag-viewer");
    let mut state = mirrored_viewer_state(&folder);
    state.compose(160, 40).expect("frame");
    let start = state.files.width;
    let border = state.files.hits.border;
    assert_eq!(border.x, start - 1);
    state.handle_raw_events(vec![
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            border.x,
            border.y + 3,
        ),
        mouse(
            MouseEventKind::Drag(MouseButton::Left),
            border.x + 8,
            border.y + 3,
        ),
        mouse(
            MouseEventKind::Up(MouseButton::Left),
            border.x + 8,
            border.y + 3,
        ),
    ]);
    assert_eq!(state.files.width, start + 8);
}

/// Drags the viewer's pane-facing edge by `delta` columns (negative is leftward).
fn drag_viewer_edge(state: &mut ClientShellState, delta: i16) {
    state.compose(160, 40).expect("frame");
    let edge = state.files.hits.viewer_border;
    assert_eq!(edge.width, 1);
    let to = edge.x.saturating_add_signed(delta);
    state.handle_raw_events(vec![
        mouse(MouseEventKind::Down(MouseButton::Left), edge.x, edge.y + 3),
        mouse(MouseEventKind::Drag(MouseButton::Left), to, edge.y + 3),
        mouse(MouseEventKind::Up(MouseButton::Left), to, edge.y + 3),
    ]);
    state.set_pane_surface(surface());
}

#[test]
fn viewer_edge_drag_resizes_the_viewer() {
    let folder = TempFolder::new("viewer-drag-plain");
    let mut state = viewer_state(
        &folder,
        false,
        ClientShellConfig::from_config(&Config::default()),
    );
    state.compose(160, 40).expect("frame");
    let before = state.layout(160, 40);
    // Unmirrored, the viewer's separator is its left edge, facing the panes.
    assert_eq!(state.files.hits.viewer_border.x, before.file_viewer.x);
    drag_viewer_edge(&mut state, -10);
    let after = state.layout(160, 40);
    assert_eq!(after.file_viewer.width, before.file_viewer.width + 10);
    assert_eq!(after.file_viewer.right(), before.file_viewer.right());
    assert_eq!(after.pane_surface.width, before.pane_surface.width - 10);
    assert_eq!(after.files_panel, before.files_panel);
    assert!(state.files.drag.is_none());
}

#[test]
fn mirrored_viewer_edge_drag_resizes_the_viewer() {
    let folder = TempFolder::new("viewer-drag-mirrored");
    let mut state = mirrored_viewer_state(&folder);
    state.compose(160, 40).expect("frame");
    let before = state.layout(160, 40);
    // Mirrored, the separator moves to the viewer's right edge.
    assert_eq!(
        state.files.hits.viewer_border.x,
        before.file_viewer.right() - 1
    );
    drag_viewer_edge(&mut state, 10);
    let after = state.layout(160, 40);
    assert_eq!(after.file_viewer.width, before.file_viewer.width + 10);
    assert_eq!(after.file_viewer.x, before.file_viewer.x);
    assert_eq!(after.pane_surface.width, before.pane_surface.width - 10);
    assert_eq!(after.files_panel, before.files_panel);
}

#[test]
fn viewer_edge_drag_keeps_both_minimums_and_persists() {
    let path = prefs_path("viewer-width");
    let folder = TempFolder::new("viewer-drag-limits");
    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = viewer_state(&folder, true, config);
    drag_viewer_edge(&mut state, 200);
    let wide = state.layout(160, 40);
    assert_eq!(
        wide.pane_surface.width,
        super::super::files_panel::MIN_PANE_COLUMNS
    );
    drag_viewer_edge(&mut state, -200);
    let narrow = state.layout(160, 40);
    assert_eq!(
        narrow.file_viewer.width,
        super::super::files_panel::VIEWER_MIN_WIDTH
    );
    let saved = super::super::preferences::load(&path).expect("saved");
    assert_eq!(
        saved.files_viewer_width,
        Some(super::super::files_panel::VIEWER_MIN_WIDTH)
    );

    let restored = ClientShellState::new(
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone()),
    );
    assert_eq!(
        restored.files.viewer_width,
        Some(super::super::files_panel::VIEWER_MIN_WIDTH)
    );
    std::fs::remove_file(path).expect("remove preferences");
}
