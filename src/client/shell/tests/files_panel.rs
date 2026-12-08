use super::*;
use crate::input::TerminalKey;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::file_viewer::{content_from_bytes, ViewerContent, VIEWER_MAX_BYTES};
use super::super::files_actions::FileMenuTarget;
use super::super::files_panel::{
    read_dir_listing_capped, relative_path, search_matches, tree_rows, walk_files, FileList,
    FileRowKind, FilesFocus, SearchEntry,
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

/// A scratch directory removed on drop.
struct TempTree(PathBuf);

impl TempTree {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "herdr-files-panel-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp tree");
        Self(path.canonicalize().expect("canonical temp tree"))
    }

    fn file(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("parent dir");
        std::fs::write(&path, content).expect("write file");
        path
    }

    fn dir(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(&path).expect("dir");
        path
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).expect("symlink");
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> RawInputEvent {
    RawInputEvent::Key(TerminalKey::new(code, modifiers))
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> RawInputEvent {
    RawInputEvent::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::empty(),
    })
}

fn snapshot_at(cwd: &Path) -> ClientShellSnapshot {
    let mut projected = snapshot();
    let cwd = cwd.display().to_string();
    projected.workspaces[0].new_workspace_cwd = cwd.clone();
    projected.panes[0].cwd = Some(cwd.clone());
    projected.panes[0].foreground_cwd = Some(cwd);
    projected
}

fn agent(pane_id: &str, workspace_id: &str, name: &str) -> ClientShellAgent {
    ClientShellAgent {
        pane_id: pane_id.into(),
        workspace_id: workspace_id.into(),
        tab_id: "tab_1".into(),
        name: None,
        display_agent: Some(name.into()),
        agent: Some(name.into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Idle,
        state_change_seq: 0,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: false,
    }
}

fn open_state(cwd: &Path) -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot_at(cwd)));
    state.set_pane_surface(surface());
    let mut outcome = ClientShellInput::default();
    state.set_files_open(true, &mut outcome);
    state.set_pane_surface(surface());
    state
}

fn row_index(state: &ClientShellState, name: &str) -> usize {
    state
        .files
        .rows()
        .iter()
        .position(|row| row.entry().is_some_and(|entry| entry.name == name))
        .unwrap_or_else(|| panic!("row {name}"))
}

fn wait_for_search(state: &mut ClientShellState) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while state.files.search.walking() {
        assert!(
            std::time::Instant::now() < deadline,
            "search walk timed out"
        );
        state.tick_files(std::time::Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn type_search(state: &mut ClientShellState, query: &str) {
    state.files.focus = Some(FilesFocus::Search);
    for ch in query.chars() {
        state.handle_raw_events(vec![key(KeyCode::Char(ch), KeyModifiers::NONE)]);
    }
    wait_for_search(state);
}

#[test]
fn toggle_files_is_prefix_e_and_edit_scrollback_moves_to_shift_e() {
    let config = Config::default();
    assert!(config.collect_diagnostics().is_empty());
    let keybinds = config.keybinds();
    assert!(matches!(
        crate::input::resolve_prefix_binding(
            &keybinds,
            &TerminalKey::new(KeyCode::Char('e'), KeyModifiers::NONE)
        ),
        Some(crate::input::KeybindMatch::Action(
            crate::input::KeybindAction::ToggleFiles
        ))
    ));
    assert!(matches!(
        crate::input::resolve_prefix_binding(
            &keybinds,
            &TerminalKey::new(KeyCode::Char('e'), KeyModifiers::SHIFT)
        ),
        Some(crate::input::KeybindMatch::Action(
            crate::input::KeybindAction::EditScrollback
        ))
    ));
}

#[test]
fn panel_starts_closed_and_the_binding_opens_it_on_the_right() {
    let tree = TempTree::new();
    tree.file("main.rs", "fn main() {}\n");
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot_at(&tree.0)));
    state.set_pane_surface(surface());
    assert!(!state.files.open);
    let closed = state.layout(120, 30);
    assert!(closed.files_panel.is_empty());
    assert!(!closed.files_toggle.is_empty());
    assert_eq!(closed.files_toggle.right(), 120);

    let mut outcome = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::ToggleFiles),
        &mut outcome,
    );
    assert!(outcome.resize && outcome.repaint);
    assert!(state.files.open);
    assert_eq!(state.files.focus, Some(FilesFocus::Tree));
    let open = state.layout(120, 30);
    assert_eq!(open.files_panel.right(), 120);
    assert_eq!(open.files_panel.width, state.files.width);
    assert_eq!(
        open.pane_surface.right(),
        open.files_panel.x,
        "the panel takes the pane surface's right columns"
    );
    assert_eq!(
        state.files.root_path(),
        Some(tree.0.as_path()),
        "root is the pane cwd"
    );
    state.set_pane_surface(surface());
    let frame = state.compose(120, 30).expect("frame");
    let rows = frame_rows(&frame);
    assert!(rows.iter().any(|row| row.contains("Files")));
    assert!(rows.iter().any(|row| row.contains("search files")));
    assert!(rows.iter().any(|row| row.contains("main.rs")));
}

#[test]
fn clicking_the_tab_bar_toggle_opens_and_closes_the_panel() {
    let tree = TempTree::new();
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot_at(&tree.0)));
    state.set_pane_surface(surface());
    state.compose(120, 30).expect("frame");
    let toggle = state.files.hits.toggle;
    assert!(!toggle.is_empty());
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Down(MouseButton::Left),
        toggle.x + 1,
        toggle.y,
    )]);
    assert!(state.files.open);
    state.set_pane_surface(surface());
    state.compose(120, 30).expect("frame");
    let toggle = state.files.hits.toggle;
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Down(MouseButton::Left),
        toggle.x + 1,
        toggle.y,
    )]);
    assert!(!state.files.open);
}

#[test]
fn panel_open_and_width_persist_in_preferences() {
    let tree = TempTree::new();
    let path = tree.0.join("prefs.json");
    let config = ClientShellConfig::from_config(&Config::default()).with_preferences_path(path);
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(snapshot_at(&tree.0)));
    state.set_pane_surface(surface());
    let mut outcome = ClientShellInput::default();
    state.set_files_open(true, &mut outcome);
    state.set_pane_surface(surface());
    state.compose(120, 30).expect("frame");
    let border = state.files.hits.border;
    state.handle_raw_events(vec![
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            border.x,
            border.y + 3,
        ),
        mouse(
            MouseEventKind::Drag(MouseButton::Left),
            border.x - 8,
            border.y + 3,
        ),
        mouse(
            MouseEventKind::Up(MouseButton::Left),
            border.x - 8,
            border.y + 3,
        ),
    ]);
    let width = state.files.width;
    assert_eq!(width, 32 + 8);
    let saved = super::super::preferences::load(&tree.0.join("prefs.json")).expect("saved");
    assert_eq!(saved.files_open, Some(true));
    assert_eq!(saved.files_width, Some(width));
    let restored = ClientShellState::new(
        ClientShellConfig::from_config(&Config::default())
            .with_preferences_path(tree.0.join("prefs.json")),
    );
    assert!(restored.files.open);
    assert_eq!(restored.files.width, width);
}

#[test]
fn worktree_space_roots_at_its_checkout() {
    let tree = TempTree::new();
    tree.dir("checkout/.git");
    let nested = tree.dir("checkout/src/deep");
    let mut projected = snapshot_at(&nested);
    projected.workspaces[0].worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: true,
    });
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    let mut outcome = ClientShellInput::default();
    state.set_files_open(true, &mut outcome);
    assert_eq!(
        state.files.root_path(),
        Some(tree.0.join("checkout").as_path())
    );
    // A plain space roots at the pane cwd instead.
    state.set_snapshot(Box::new({
        let mut plain = snapshot_at(&nested);
        plain.revision = 2;
        plain
    }));
    assert_eq!(state.files.root_path(), Some(nested.as_path()));
}

#[cfg(unix)]
#[test]
fn symlinks_show_targets_broken_links_are_red_and_loops_stop() {
    let tree = TempTree::new();
    tree.file("real/inner.txt", "x");
    tree.file(".hidden", "x");
    symlink(&tree.0.join("real"), &tree.0.join("linkdir"));
    symlink(&tree.0.join("missing"), &tree.0.join("broken"));
    symlink(&tree.0, &tree.0.join("real/up"));
    let mut state = open_state(&tree.0);
    let rows = state.files.rows();
    let broken = rows
        .iter()
        .filter_map(|row| row.entry())
        .find(|entry| entry.name == "broken")
        .expect("broken row");
    assert!(broken.broken && !broken.openable());
    let linkdir = rows
        .iter()
        .filter_map(|row| row.entry())
        .find(|entry| entry.name == "linkdir")
        .expect("dir link");
    assert!(linkdir.is_dir());

    // Expanding a directory symlink lists it; a link back to an ancestor stops.
    let index = row_index(&state, "linkdir");
    state.files.selected = index;
    state.handle_raw_events(vec![key(KeyCode::Enter, KeyModifiers::NONE)]);
    let up_index = state
        .files
        .rows()
        .iter()
        .position(|row| row.entry().is_some_and(|entry| entry.name == "up"))
        .expect("up link inside linkdir");
    state.files.selected = up_index;
    state.handle_raw_events(vec![key(KeyCode::Enter, KeyModifiers::NONE)]);
    let up_row = state.files.rows()[up_index].clone();
    assert!(matches!(
        up_row.kind,
        FileRowKind::Entry {
            looped: true,
            expanded: false,
            ..
        }
    ));

    let frame = state.compose(140, 30).expect("frame");
    let panel = state.files.hits.panel;
    let rows_text = frame_rows(&frame);
    assert!(rows_text.iter().any(|row| row.contains("linkdir → ")));
    let buffer = frame.to_ratatui_buffer().expect("buffer");
    let position = cell_symbol_position(&frame, panel, "broken");
    assert_eq!(buffer[position].fg, state.config.palette.red);
    let position = cell_symbol_position(&frame, panel, ".hidden");
    assert_eq!(buffer[position].fg, state.config.palette.overlay0);
    assert!(rows_text.iter().any(|row| row.contains("↻ up")));
}

#[test]
fn big_directories_are_capped_with_a_more_row() {
    let tree = TempTree::new();
    for index in 0..5 {
        tree.file(&format!("f{index}.txt"), "x");
    }
    let listing = read_dir_listing_capped(&tree.0, 3);
    assert_eq!(listing.entries.len(), 3);
    assert_eq!(listing.more, 2);
    let mut listings = std::collections::HashMap::new();
    listings.insert(tree.0.clone(), listing);
    let rows = tree_rows(&tree.0, &listings, &Default::default());
    assert_eq!(
        rows.last().map(|row| &row.kind),
        Some(&FileRowKind::More(2))
    );
}

#[test]
fn enter_opens_a_read_only_viewer_between_panes_and_tree() {
    let tree = TempTree::new();
    tree.file("notes.txt", "one\n\ttwo\nthree\n");
    let mut state = open_state(&tree.0);
    state.files.selected = row_index(&state, "notes.txt");
    state.handle_raw_events(vec![key(KeyCode::Enter, KeyModifiers::NONE)]);
    let viewer = state.files.viewer.as_ref().expect("viewer");
    assert_eq!(
        viewer.content,
        ViewerContent::Lines(vec!["one".into(), "    two".into(), "three".into()])
    );
    assert_eq!(state.files.focus, Some(FilesFocus::Viewer));
    let layout = state.layout(140, 30);
    assert_eq!(layout.file_viewer.right(), layout.files_panel.x);
    assert_eq!(layout.pane_surface.right(), layout.file_viewer.x);
    state.set_pane_surface(surface());
    let frame = state.compose(140, 30).expect("frame");
    let rows = frame_rows(&frame);
    assert!(rows.iter().any(|row| row.contains("1 one")));
    assert!(rows.iter().any(|row| row.contains("3 three")));
    // Esc closes the viewer and gives the pane its columns back.
    state.handle_raw_events(vec![key(KeyCode::Esc, KeyModifiers::NONE)]);
    assert!(state.files.viewer.is_none());
    assert!(state.layout(140, 30).file_viewer.is_empty());
}

#[test]
fn binary_and_large_files_show_a_notice() {
    assert!(matches!(
        content_from_bytes(b"abc\0def"),
        ViewerContent::Notice(notice) if notice.contains("binary")
    ));
    let large = vec![b'a'; usize::try_from(VIEWER_MAX_BYTES).unwrap() + 1];
    assert!(matches!(
        content_from_bytes(&large),
        ViewerContent::Notice(notice) if notice.contains("larger")
    ));
}

fn viewer_state(tree: &TempTree) -> ClientShellState {
    let lines = (1..=30)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    tree.file("src/main.rs", &lines);
    let mut projected = snapshot_at(&tree.0);
    projected.agents = vec![
        agent("pane_2", "ws_1", "codex"),
        agent("pane_3", "ws_1", "claude"),
        agent("pane_9", "ws_other", "pi"),
    ];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    let mut outcome = ClientShellInput::default();
    state.set_files_open(true, &mut outcome);
    state.files.selected = row_index(&state, "src");
    state.handle_raw_events(vec![key(KeyCode::Enter, KeyModifiers::NONE)]);
    state.files.selected = row_index(&state, "main.rs");
    state.handle_raw_events(vec![key(KeyCode::Enter, KeyModifiers::NONE)]);
    state.set_pane_surface(surface());
    state.compose(160, 40).expect("frame");
    state
}

#[test]
fn shift_arrows_select_whole_lines() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    for _ in 0..12 {
        state.handle_raw_events(vec![key(KeyCode::Down, KeyModifiers::NONE)]);
    }
    state.handle_raw_events(vec![key(KeyCode::Down, KeyModifiers::SHIFT)]);
    let viewer = state.files.viewer.as_ref().expect("viewer");
    assert_eq!(viewer.selection(), Some((12, 13)));
    assert_eq!(viewer.mention_fragment(), "#L13-14");
}

#[test]
fn mouse_drag_selects_lines_and_mention_pastes_without_enter() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    // Pane 3 was focused last, so it is offered first.
    let mut focused = state.snapshot.as_deref().expect("snapshot").clone();
    focused.revision = 2;
    focused.focused_pane_id = Some("pane_2".into());
    state.set_snapshot(Box::new(focused.clone()));
    focused.revision = 3;
    focused.focused_pane_id = Some("pane_3".into());
    state.set_snapshot(Box::new(focused.clone()));
    focused.revision = 4;
    focused.focused_pane_id = Some("pane_1".into());
    state.set_snapshot(Box::new(focused));
    state.set_pane_surface(PaneSurfaceFrame {
        projection_revision: 4,
        ..surface()
    });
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
    let labels = menu
        .items()
        .iter()
        .map(|item| item.label.to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        labels,
        [
            "Mention to agent ▸",
            "Copy path",
            "Copy relative path",
            "Open in file manager",
            "Open with default app"
        ]
    );
    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(0, &mut outcome);
    let Some(ClientShellOverlay::ContextMenu(menu)) = state.overlay.as_ref() else {
        panic!("agent submenu");
    };
    let labels = menu
        .items()
        .iter()
        .map(|item| item.label.to_string())
        .collect::<Vec<_>>();
    assert_eq!(labels, ["claude · tab 1", "codex · tab 1"]);
    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(0, &mut outcome);
    assert!(state.overlay.is_none());
    let pasted = outcome
        .requests
        .iter()
        .find_map(|request| match request {
            ClientMessage::ClientShellPaneInput { pane_id, events } => {
                Some((pane_id.clone(), events.clone()))
            }
            _ => None,
        })
        .expect("paste request");
    assert_eq!(pasted.0, "pane_3");
    assert_eq!(
        pasted.1,
        [ClientPaneInputEvent::Paste("@src/main.rs#L13-14".into())]
    );
    assert_eq!(state.files.focus, None);
}

#[test]
fn single_line_and_whole_file_mentions() {
    let target = FileMenuTarget {
        path: "/repo/src/main.rs".into(),
        rel: "src/main.rs".into(),
        is_dir: false,
        openable: true,
        lines: Some((12, 12)),
        workspace_id: None,
        agents: None,
    };
    assert_eq!(target.mention_text(), "@src/main.rs#L13");
    let whole = FileMenuTarget {
        lines: None,
        ..target
    };
    assert_eq!(whole.mention_text(), "@src/main.rs");
    assert_eq!(
        relative_path(Some(Path::new("/repo")), Path::new("/repo/src/main.rs")),
        "src/main.rs"
    );
    assert_eq!(
        relative_path(Some(Path::new("/repo")), Path::new("/elsewhere/x")),
        "/elsewhere/x"
    );
}

#[test]
fn tree_menu_copies_paths_and_opens_with_the_desktop() {
    let tree = TempTree::new();
    let file = tree.file("docs/readme.md", "hi");
    let mut state = open_state(&tree.0);
    state.files.selected = row_index(&state, "docs");
    state.handle_raw_events(vec![key(KeyCode::Enter, KeyModifiers::NONE)]);
    state.compose(140, 30).expect("frame");
    let index = row_index(&state, "readme.md");
    let rect = state
        .files
        .hits
        .rows
        .iter()
        .find(|(_, row)| *row == index)
        .expect("readme row")
        .0;
    let open_menu = |state: &mut ClientShellState| {
        state.handle_raw_events(vec![mouse(
            MouseEventKind::Down(MouseButton::Right),
            rect.x + 4,
            rect.y,
        )]);
    };
    let actions = |state: &mut ClientShellState, item: usize| {
        let mut outcome = ClientShellInput::default();
        state.activate_context_menu_item(item, &mut outcome);
        outcome.actions
    };
    open_menu(&mut state);
    assert!(matches!(
        actions(&mut state, 1).as_slice(),
        [ClientShellAction::ClipboardWriteWithNotice { bytes, .. }]
            if bytes == file.display().to_string().as_bytes()
    ));
    open_menu(&mut state);
    assert!(matches!(
        actions(&mut state, 2).as_slice(),
        [ClientShellAction::ClipboardWriteWithNotice { bytes, .. }] if bytes == b"docs/readme.md"
    ));
    open_menu(&mut state);
    assert!(matches!(
        actions(&mut state, 3).as_slice(),
        [ClientShellAction::OpenLocalPath(path)] if path == &tree.0.join("docs")
    ));
    open_menu(&mut state);
    assert!(matches!(
        actions(&mut state, 4).as_slice(),
        [ClientShellAction::OpenLocalPath(path)] if path == &file
    ));
}

#[test]
fn remote_endpoints_show_a_local_only_notice() {
    let tree = TempTree::new();
    let mut state = open_state(&tree.0);
    let layout = state.layout(120, 30);
    let mut buffer = Buffer::empty(Rect::new(0, 0, 120, 30));
    super::super::files_render::render_files_columns(
        &mut buffer,
        &layout,
        &mut state.files,
        false,
        false,
        &state.config.palette,
    );
    let text = (0..30)
        .map(|y| {
            (0..120)
                .map(|x| buffer[(x, y)].symbol().to_owned())
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert!(text.iter().any(|row| row.contains("files are local only")));
    assert!(state.files.hits.rows.is_empty());
}

fn list(rels: &[&str]) -> FileList {
    FileList {
        entries: rels
            .iter()
            .map(|rel| SearchEntry {
                rel: (*rel).into(),
                is_dir: false,
            })
            .collect(),
        truncated: false,
    }
}

#[test]
fn search_matches_names_and_path_segments_case_insensitively() {
    let files = list(&[
        "src/client/shell/sidebar.rs",
        "src/client/shell/agent_sidebar.rs",
        "docs/Sidebar.md",
        "src/main.rs",
    ]);
    let rels = |query: &str| {
        search_matches(&files, query, 50)
            .into_iter()
            .map(|hit| files.entries[hit.index].rel.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(rels("shell/side"), ["src/client/shell/sidebar.rs"]);
    assert_eq!(
        rels("SIDEBAR"),
        [
            "docs/Sidebar.md",
            "src/client/shell/sidebar.rs",
            "src/client/shell/agent_sidebar.rs"
        ]
    );
    assert_eq!(rels("client")[0], "src/client/shell/sidebar.rs");
    assert!(rels("nothing").is_empty());
    let hit = search_matches(&files, "main", 50)[0];
    assert_eq!(hit.range, Some((4, 8)));
}

#[test]
fn search_walk_skips_build_dirs_caps_and_does_not_follow_links() {
    let tree = TempTree::new();
    tree.file("src/lib.rs", "x");
    tree.file(".git/HEAD", "x");
    tree.file("node_modules/pkg/index.js", "x");
    tree.file("target/debug/out", "x");
    tree.file(".worktrees/feat/a.rs", "x");
    #[cfg(unix)]
    symlink(&tree.0.join("src"), &tree.0.join("srclink"));
    let walked = walk_files(&tree.0, 100);
    let rels = walked
        .entries
        .iter()
        .map(|entry| entry.rel.as_str())
        .collect::<Vec<_>>();
    assert!(rels.contains(&"src"));
    assert!(rels.contains(&"src/lib.rs"));
    for skipped in [".git", "node_modules", "target", ".worktrees"] {
        assert!(
            !rels.iter().any(|rel| rel.starts_with(skipped)),
            "{skipped} walked: {rels:?}"
        );
    }
    #[cfg(unix)]
    {
        assert!(rels.contains(&"srclink"));
        assert!(!rels.contains(&"srclink/lib.rs"));
    }
    assert!(!walked.truncated);
    let capped = walk_files(&tree.0, 2);
    assert_eq!(capped.entries.len(), 2);
    assert!(capped.truncated);
}

#[test]
fn search_results_open_files_in_the_viewer_and_reveal_dirs() {
    let tree = TempTree::new();
    tree.file("src/client/shell/sidebar.rs", "fn sidebar() {}\n");
    tree.file("node_modules/shell/sidebar.js", "x");
    let mut state = open_state(&tree.0);
    // Clicking the always-visible field focuses it.
    state.compose(140, 30).expect("frame");
    let search = state.files.hits.search;
    state.files.focus = None;
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Down(MouseButton::Left),
        search.x + 4,
        search.y,
    )]);
    assert_eq!(state.files.focus, Some(FilesFocus::Search));
    type_search(&mut state, "shell/side");
    let results = (0..state.files.search.results.len())
        .filter_map(|index| state.files.search.result_entry(index))
        .map(|entry| entry.rel.clone())
        .collect::<Vec<_>>();
    assert_eq!(results, ["src/client/shell/sidebar.rs"]);
    state.set_pane_surface(surface());
    let frame = state.compose(140, 30).expect("frame");
    assert!(frame_rows(&frame)
        .iter()
        .any(|row| row.contains("src/client/shell/sidebar.rs")));
    state.handle_raw_events(vec![key(KeyCode::Enter, KeyModifiers::NONE)]);
    let viewer = state.files.viewer.as_ref().expect("viewer from search");
    assert_eq!(viewer.path, tree.0.join("src/client/shell/sidebar.rs"));

    // A directory result clears the search and reveals it in the tree.
    state.files.focus = Some(FilesFocus::Search);
    state.handle_raw_events(vec![key(KeyCode::Esc, KeyModifiers::NONE)]);
    assert!(!state.files.search.active());
    type_search(&mut state, "client");
    state.handle_raw_events(vec![key(KeyCode::Enter, KeyModifiers::NONE)]);
    assert!(!state.files.search.active());
    assert!(state.files.expanded.contains(&tree.0.join("src/client")));
    let selected = state.files.rows()[state.files.selected].clone();
    assert_eq!(
        selected.entry().map(|entry| entry.name.as_str()),
        Some("client")
    );
}

#[test]
fn panel_keys_do_not_reach_the_pane_and_esc_returns_focus() {
    let tree = TempTree::new();
    tree.file("a.txt", "x");
    let mut state = open_state(&tree.0);
    let outcome = state.handle_raw_events(vec![key(KeyCode::Char('j'), KeyModifiers::NONE)]);
    assert!(outcome.requests.is_empty());
    state.handle_raw_events(vec![key(KeyCode::Esc, KeyModifiers::NONE)]);
    assert_eq!(state.files.focus, None);
    let outcome = state.handle_raw_events(vec![key(KeyCode::Char('j'), KeyModifiers::NONE)]);
    assert!(!outcome.requests.is_empty(), "the pane gets keys again");
}

fn resize_state(tree: &TempTree) -> ClientShellState {
    let path = tree.0.join("prefs.json");
    let config = ClientShellConfig::from_config(&Config::default()).with_preferences_path(path);
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(snapshot_at(&tree.0)));
    state.set_pane_surface(surface());
    let mut outcome = ClientShellInput::default();
    state.set_files_open(true, &mut outcome);
    state.set_pane_surface(surface());
    state.compose(160, 40).expect("frame");
    state
}

fn saved_files_width(tree: &TempTree) -> Option<u16> {
    super::super::preferences::load(&tree.0.join("prefs.json")).and_then(|saved| saved.files_width)
}

#[test]
fn angle_brackets_resize_the_focused_tree_and_persist() {
    let tree = TempTree::new();
    tree.file("a.txt", "x");
    let mut state = resize_state(&tree);
    let start = state.files.width;
    let outcome = state.handle_raw_events(vec![key(KeyCode::Char('>'), KeyModifiers::SHIFT)]);
    assert!(outcome.requests.is_empty(), "the pane gets no keys");
    assert_eq!(state.files.width, start + 2);
    assert_eq!(saved_files_width(&tree), Some(start + 2));
    state.handle_raw_events(vec![
        key(KeyCode::Char('<'), KeyModifiers::NONE),
        key(KeyCode::Char('<'), KeyModifiers::NONE),
    ]);
    assert_eq!(state.files.width, start - 2);
    assert_eq!(saved_files_width(&tree), Some(start - 2));
    state.set_pane_surface(surface());
    state.compose(160, 40).expect("frame");
    assert_eq!(state.files.hits.panel.width, start - 2);
}

#[test]
fn shift_arrows_move_the_panel_edge_and_keep_the_tree_selection() {
    let tree = TempTree::new();
    tree.dir("src");
    let mut state = resize_state(&tree);
    let start = state.files.width;
    let selected = state.files.selected;
    state.handle_raw_events(vec![key(KeyCode::Left, KeyModifiers::SHIFT)]);
    assert_eq!(state.files.width, start + 2);
    state.handle_raw_events(vec![
        key(KeyCode::Right, KeyModifiers::SHIFT),
        key(KeyCode::Right, KeyModifiers::SHIFT),
    ]);
    assert_eq!(state.files.width, start - 2);
    assert_eq!(state.files.selected, selected);
    assert_eq!(state.files.focus, Some(FilesFocus::Tree));
}

#[test]
fn keyboard_resize_clamps_to_the_drag_limits() {
    let tree = TempTree::new();
    let mut state = resize_state(&tree);
    for _ in 0..80 {
        state.handle_raw_events(vec![key(KeyCode::Char('<'), KeyModifiers::NONE)]);
    }
    assert_eq!(state.files.width, 20);
    for _ in 0..80 {
        state.handle_raw_events(vec![key(KeyCode::Char('>'), KeyModifiers::NONE)]);
    }
    assert_eq!(state.files.width, 100);
}

#[test]
fn viewer_focus_resizes_the_panel_too() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    assert_eq!(state.files.focus, Some(FilesFocus::Viewer));
    let start = state.files.width;
    state.handle_raw_events(vec![key(KeyCode::Char('>'), KeyModifiers::NONE)]);
    assert_eq!(state.files.width, start + 2);
    state.handle_raw_events(vec![key(KeyCode::Right, KeyModifiers::SHIFT)]);
    assert_eq!(state.files.width, start);
    assert!(state.files.viewer.is_some());
}

#[test]
fn search_field_types_angle_brackets_instead_of_resizing() {
    let tree = TempTree::new();
    let mut state = resize_state(&tree);
    let start = state.files.width;
    state.handle_raw_events(vec![key(KeyCode::Char('/'), KeyModifiers::NONE)]);
    assert_eq!(state.files.focus, Some(FilesFocus::Search));
    state.handle_raw_events(vec![key(KeyCode::Char('<'), KeyModifiers::NONE)]);
    assert_eq!(state.files.width, start);
    assert_eq!(state.files.search.query.as_str(), "<");
}

#[test]
fn resize_mode_moves_the_files_edge_when_the_panel_has_focus() {
    let tree = TempTree::new();
    let mut state = resize_state(&tree);
    let start = state.files.width;
    assert!(state.handle_input_bytes(&[0x02]).actions.is_empty());
    assert!(state.handle_input_bytes(b"r").actions.is_empty());
    assert_eq!(state.mode, ClientShellMode::Resize);
    let grow = state.handle_input_bytes(b"h");
    assert!(
        grow.actions.is_empty(),
        "no pane resize while files has focus"
    );
    assert_eq!(state.files.width, start + 2);
    state.handle_input_bytes(b"\x1b[D");
    assert_eq!(state.files.width, start + 4);
    state.handle_input_bytes(b"l");
    assert_eq!(state.files.width, start + 2);
    assert!(state.handle_input_bytes(b"j").actions.is_empty());
    assert_eq!(state.mode, ClientShellMode::Resize);
    state.handle_input_bytes(b"\r");
    assert_eq!(state.mode, ClientShellMode::Terminal);
    assert_eq!(saved_files_width(&tree), Some(start + 2));
    assert_eq!(state.files.focus, Some(FilesFocus::Tree));
}

#[test]
fn editor_resolution_order_and_args() {
    use super::super::file_viewer::resolve_editor;
    let all = |program: &str| Some(PathBuf::from(format!("/bin/{program}")));
    let only = |known: &'static [&'static str]| {
        move |program: &str| {
            known
                .contains(&program)
                .then(|| PathBuf::from(format!("/bin/{program}")))
        }
    };
    assert_eq!(
        resolve_editor(Some("hx"), Some("vim"), all),
        Some(vec!["/bin/hx".to_owned()])
    );
    assert_eq!(
        resolve_editor(Some("hx"), Some("vim"), only(&["vim", "micro"])),
        Some(vec!["/bin/vim".to_owned()])
    );
    assert_eq!(
        resolve_editor(Some("  "), None, all),
        Some(vec!["/bin/micro".to_owned()])
    );
    assert_eq!(
        resolve_editor(None, None, only(&["nano"])),
        Some(vec!["/bin/nano".to_owned()])
    );
    assert_eq!(resolve_editor(None, Some("vim"), only(&[])), None);
    assert_eq!(
        resolve_editor(None, Some("code --wait"), all),
        Some(vec!["/bin/code".to_owned(), "--wait".to_owned()])
    );
}

#[test]
fn is_text_file_detects_binary() {
    use super::super::file_viewer::is_text_file;
    let tree = TempTree::new();
    let text = tree.file("a.txt", "hello\n");
    let binary = tree.0.join("b.bin");
    std::fs::write(&binary, b"ab\0cd").expect("binary");
    assert!(is_text_file(&text).expect("text"));
    assert!(!is_text_file(&binary).expect("binary"));
}

fn numbered(count: usize) -> String {
    (1..=count)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn reload_keeps_scroll_and_picks_up_new_content() {
    let tree = TempTree::new();
    let path = tree.file("a.txt", &numbered(50));
    let mut viewer = super::super::file_viewer::FileViewer::load(&path);
    viewer.view_rows = 10;
    viewer.move_cursor(20, false);
    let scroll = viewer.scroll;
    assert!(scroll > 0);
    std::fs::write(&path, format!("new first\n{}", numbered(60))).expect("rewrite");
    viewer.reload();
    assert_eq!(viewer.line_count(), 61);
    assert_eq!(viewer.scroll, scroll);
    assert_eq!(viewer.cursor, 20);
    assert!(matches!(&viewer.content, ViewerContent::Lines(lines) if lines[0] == "new first"));
}

#[test]
fn reload_clamps_scroll_and_drops_selection() {
    let tree = TempTree::new();
    let path = tree.file("a.txt", &numbered(50));
    let mut viewer = super::super::file_viewer::FileViewer::load(&path);
    viewer.view_rows = 10;
    viewer.move_cursor(45, false);
    viewer.move_cursor(2, true);
    viewer.status = Some("old".into());
    std::fs::write(&path, numbered(5)).expect("rewrite");
    viewer.reload();
    assert_eq!(viewer.line_count(), 5);
    assert_eq!(viewer.cursor, 4);
    assert_eq!(viewer.scroll, 0);
    assert_eq!(viewer.selection(), None);
    assert_eq!(viewer.status, None);
}

fn stub_editor() -> Option<Vec<String>> {
    Some(vec!["/bin/micro".to_owned()])
}

fn no_editor() -> Option<Vec<String>> {
    None
}

/// Presses `e` in the viewer and returns the edit request id and params.
fn press_edit(state: &mut ClientShellState) -> (String, crate::api::schema::PaneEditFileParams) {
    state.files.editor = stub_editor;
    let outcome = state.handle_raw_events(vec![key(KeyCode::Char('e'), KeyModifiers::NONE)]);
    outcome
        .actions
        .iter()
        .find_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => match &request.method {
                crate::api::schema::Method::PaneEditFile(params) => {
                    Some((request.id.clone(), params.clone()))
                }
                _ => None,
            },
            _ => None,
        })
        .expect("edit request")
}

fn editor_pane_result(pane_id: &str) -> crate::api::schema::ResponseResult {
    let crate::api::schema::ResponseResult::PaneInfo { mut pane } = pane_scroll_result(0, 0, 0)
    else {
        unreachable!()
    };
    pane.pane_id = pane_id.into();
    crate::api::schema::ResponseResult::PaneInfo { pane }
}

/// Publishes the next snapshot revision, with or without the editor pane.
fn publish_editor_pane(state: &mut ClientShellState, editor_cwd: Option<&Path>) {
    let mut next = state.snapshot.as_deref().expect("snapshot").clone();
    next.revision += 1;
    next.panes.retain(|pane| pane.pane_id != "pane_7");
    if let Some(cwd) = editor_cwd {
        let mut pane = next.panes[0].clone();
        pane.pane_id = "pane_7".into();
        pane.cwd = Some(cwd.display().to_string());
        pane.foreground_cwd = Some(cwd.display().to_string());
        next.panes.push(pane);
        next.focused_pane_id = Some("pane_7".into());
    } else {
        next.focused_pane_id = Some("pane_1".into());
    }
    state.set_snapshot(Box::new(next));
}

/// Runs a whole editor session whose editor writes `content` before exiting.
fn edit_cycle(state: &mut ClientShellState, tree: &TempTree, content: &str) {
    let (request_id, _) = press_edit(state);
    state.handle_endpoint_result("boot-1", &request_id, Ok(editor_pane_result("pane_7")));
    publish_editor_pane(state, Some(&tree.0.join("src")));
    std::fs::write(tree.0.join("src/main.rs"), content).expect("editor writes");
    publish_editor_pane(state, None);
    state.set_pane_surface(surface());
    state.compose(160, 40).expect("frame");
}

#[test]
fn e_opens_the_file_in_the_resolved_editor() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    let (_, params) = press_edit(&mut state);
    assert_eq!(params.pane_id, "pane_1");
    assert_eq!(params.editor, ["/bin/micro"]);
    assert_eq!(
        params.path,
        tree.0.join("src/main.rs").display().to_string()
    );
    assert!(state.files.edit.is_some());
    // Pressing `e` again while the request is pending sends nothing.
    let again = state.handle_raw_events(vec![key(KeyCode::Char('e'), KeyModifiers::NONE)]);
    assert!(again.actions.is_empty());
    // The editor takes the viewer's place once its pane is on screen.
    let (request_id, _) = state
        .pending_requests
        .iter()
        .find(|(_, pending)| pending.method_name == "pane.edit_file")
        .map(|(id, pending)| (id.clone(), pending.method_name.clone()))
        .expect("pending edit");
    state.handle_endpoint_result("boot-1", &request_id, Ok(editor_pane_result("pane_7")));
    assert!(state.files.viewer.is_some());
    publish_editor_pane(&mut state, Some(&tree.0.join("src")));
    assert!(state.files.viewer.is_none());
    assert!(state.layout(160, 40).file_viewer.is_empty());
}

#[test]
fn e_without_an_editor_shows_a_notice() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    state.files.editor = no_editor;
    let outcome = state.handle_raw_events(vec![key(KeyCode::Char('e'), KeyModifiers::NONE)]);
    assert!(outcome.actions.is_empty());
    let viewer = state.files.viewer.as_ref().expect("viewer stays");
    assert_eq!(
        viewer.status.as_deref(),
        Some("No editor found: set $EDITOR or install micro")
    );
    state.handle_raw_events(vec![key(KeyCode::Down, KeyModifiers::NONE)]);
    assert_eq!(state.files.viewer.as_ref().expect("viewer").status, None);
}

#[test]
fn e_on_a_binary_file_shows_a_notice() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    std::fs::write(tree.0.join("src/main.rs"), b"ab\0cd").expect("binary");
    state.files.editor = stub_editor;
    let outcome = state.handle_raw_events(vec![key(KeyCode::Char('e'), KeyModifiers::NONE)]);
    assert!(outcome.actions.is_empty());
    assert_eq!(
        state
            .files
            .viewer
            .as_ref()
            .expect("viewer")
            .status
            .as_deref(),
        Some("Binary file: not opened in an editor")
    );
}

#[test]
fn editor_exit_restores_the_reloaded_viewer() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    tree.file("src/main.rs", &numbered(100));
    state.files.viewer.as_mut().expect("viewer").reload();
    state.handle_raw_events(vec![key(KeyCode::Char('G'), KeyModifiers::NONE)]);
    let scroll = state.files.viewer.as_ref().expect("viewer").scroll;
    assert!(scroll > 0);
    edit_cycle(&mut state, &tree, &format!("edited\n{}", numbered(120)));
    assert!(state.files.edit.is_none());
    let viewer = state.files.viewer.as_ref().expect("viewer back");
    assert_eq!(viewer.line_count(), 121);
    assert_eq!(viewer.scroll, scroll);
    assert_eq!(viewer.cursor, 99);
    assert!(matches!(&viewer.content, ViewerContent::Lines(lines) if lines[0] == "edited"));
    assert_eq!(state.files.focus, Some(FilesFocus::Viewer));
    assert!(!state.layout(160, 40).file_viewer.is_empty());
}

#[test]
fn selection_and_mention_after_editor_reload() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    edit_cycle(&mut state, &tree, &numbered(40));
    state.handle_raw_events(vec![key(KeyCode::Char('G'), KeyModifiers::NONE)]);
    for _ in 0..5 {
        state.handle_raw_events(vec![key(KeyCode::Up, KeyModifiers::NONE)]);
    }
    state.handle_raw_events(vec![key(KeyCode::Down, KeyModifiers::SHIFT)]);
    let viewer = state.files.viewer.as_ref().expect("viewer");
    assert_eq!(viewer.selection(), Some((34, 35)));
    assert_eq!(viewer.mention_fragment(), "#L35-36");

    state.handle_raw_events(vec![key(KeyCode::Char('m'), KeyModifiers::NONE)]);
    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(0, &mut outcome);
    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(0, &mut outcome);
    let pasted = outcome
        .requests
        .iter()
        .find_map(|request| match request {
            ClientMessage::ClientShellPaneInput { events, .. } => Some(events.clone()),
            _ => None,
        })
        .expect("paste request");
    assert_eq!(
        pasted,
        [ClientPaneInputEvent::Paste("@src/main.rs#L35-36".into())]
    );
}

#[test]
fn edit_error_response_restores_viewer() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    let (request_id, _) = press_edit(&mut state);
    state.handle_endpoint_result(
        "boot-1",
        &request_id,
        Err(ClientShellEndpointError {
            code: Some("edit_file_failed".into()),
            message: "spawn failed".into(),
        }),
    );
    assert!(state.files.edit.is_none());
    assert!(state.files.viewer.is_some());
    assert_eq!(state.files.focus, Some(FilesFocus::Viewer));
}

#[test]
fn root_does_not_follow_the_editor_pane() {
    let tree = TempTree::new();
    let elsewhere = TempTree::new();
    let mut state = viewer_state(&tree);
    let root = state.files.root_path().map(Path::to_path_buf);
    let (request_id, _) = press_edit(&mut state);
    state.handle_endpoint_result("boot-1", &request_id, Ok(editor_pane_result("pane_7")));
    publish_editor_pane(&mut state, Some(&elsewhere.0));
    assert_eq!(state.files.root_path().map(Path::to_path_buf), root);
    publish_editor_pane(&mut state, None);
    assert_eq!(state.files.root_path().map(Path::to_path_buf), root);
}

/// A pane surface with the focused pane and the editor split right of it.
fn editor_split_surface() -> PaneSurfaceFrame {
    let mut frame = surface();
    let mut editor = frame.panes[0].clone();
    frame.panes[0].focused = false;
    frame.panes[0].rect.width = 2;
    editor.pane_id = "pane_7".into();
    editor.rect.x = 3;
    editor.rect.width = 1;
    frame.panes.push(editor);
    frame.splits.push(PaneSurfaceSplit {
        direction: PaneSurfaceSplitDirection::Horizontal,
        pos: 2,
        area: SurfaceRect {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        },
        hit_rect: SurfaceRect {
            x: 2,
            y: 0,
            width: 1,
            height: 2,
        },
        path: Vec::new(),
    });
    frame
}

/// Opens the editor and puts its pane on screen beside the focused pane.
fn editing_state(tree: &TempTree) -> ClientShellState {
    let mut state = viewer_state(tree);
    let (request_id, _) = press_edit(&mut state);
    state.handle_endpoint_result("boot-1", &request_id, Ok(editor_pane_result("pane_7")));
    publish_editor_pane(&mut state, Some(&tree.0.join("src")));
    let mut frame = editor_split_surface();
    frame.projection_revision = state.snapshot.as_deref().expect("snapshot").revision;
    state.set_pane_surface(frame);
    state.compose(160, 40).expect("frame");
    assert_eq!(state.hits.pane_splits.len(), 1, "editor border is a split");
    state
}

#[test]
fn edit_request_sizes_the_editor_split_to_the_viewer_width() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    let viewer = state.files.hits.viewer.width;
    assert!(viewer > 0);
    let (_, params) = press_edit(&mut state);
    // The focused pane keeps its 4 columns; the editor gets the viewer's.
    let expected = 4.0 / f32::from(4 + viewer);
    let ratio = params.ratio.expect("ratio");
    assert!(
        (ratio - expected).abs() < f32::EPSILON,
        "{ratio} != {expected}"
    );
}

#[test]
fn edit_request_leaves_the_ratio_to_the_endpoint_without_a_surface() {
    let tree = TempTree::new();
    let mut state = viewer_state(&tree);
    state.pane_surface = None;
    let (_, params) = press_edit(&mut state);
    assert_eq!(params.ratio, None);
}

#[test]
fn resize_mode_resizes_the_editor_pane() {
    let tree = TempTree::new();
    let mut state = editing_state(&tree);
    assert!(state.files.viewer.is_none());
    let width = state.files.width;
    state.handle_input_bytes(&[0x02]);
    state.handle_input_bytes(b"r");
    assert_eq!(state.mode, ClientShellMode::Resize);
    for (key, direction) in [
        (&b"h"[..], crate::api::schema::PaneDirection::Left),
        (&b"l"[..], crate::api::schema::PaneDirection::Right),
    ] {
        let resize = state.handle_input_bytes(key);
        let [ClientShellAction::Endpoint { request, .. }] = &resize.actions[..] else {
            panic!("editor resize should use the endpoint API");
        };
        assert!(matches!(
            &request.method,
            crate::api::schema::Method::PaneResize(params)
                if params.pane_id.as_deref() == Some("pane_7") && params.direction == direction
        ));
    }
    assert_eq!(state.files.width, width, "the files edge stays put");
    state.handle_input_bytes(b"\r");
    assert_eq!(state.mode, ClientShellMode::Terminal);
}

#[test]
fn dragging_the_editor_border_sets_the_split_ratio() {
    let tree = TempTree::new();
    let mut state = editing_state(&tree);
    let width = state.files.width;
    let split = state.hits.pane_splits[0].clone();
    let mouse = |kind, column| {
        RawInputEvent::Mouse(MouseEvent {
            kind,
            column,
            row: split.hit_rect.y,
            modifiers: KeyModifiers::empty(),
        })
    };
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Down(MouseButton::Left),
        split.hit_rect.x,
    )]);
    let drag = state.handle_raw_events(vec![mouse(
        MouseEventKind::Drag(MouseButton::Left),
        split.area.x + 1,
    )]);
    let [ClientShellAction::Endpoint { request, .. }] = &drag.actions[..] else {
        panic!("editor border drag should use the endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::LayoutSetSplitRatio(params)
            if params.path.is_empty() && params.ratio < 0.5
    ));
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Up(MouseButton::Left),
        split.area.x + 1,
    )]);
    assert!(state.chrome_drag.is_none());
    assert_eq!(state.files.width, width, "the files edge stays put");
}

#[test]
fn editor_exit_after_resize_restores_the_viewer() {
    let tree = TempTree::new();
    let mut state = editing_state(&tree);
    state.handle_input_bytes(&[0x02]);
    state.handle_input_bytes(b"r");
    state.handle_input_bytes(b"h");
    state.handle_input_bytes(b"\r");
    publish_editor_pane(&mut state, None);
    state.set_pane_surface(surface());
    state.compose(160, 40).expect("frame");
    let viewer = state.files.viewer.as_ref().expect("viewer back");
    assert_eq!(state.files.focus, Some(FilesFocus::Viewer));
    assert_eq!(viewer.path, tree.0.join("src/main.rs"));
    assert!(state.files.edit.is_none());
}
