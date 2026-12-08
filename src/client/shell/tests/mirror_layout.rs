use super::*;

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
