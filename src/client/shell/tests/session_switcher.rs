use super::super::session_switcher::{validate_new_session_name, ClientSessionEntry};
use super::*;

fn shell() -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_home_session_name("bukumed");
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state.compose(100, 28).expect("frame");
    state
}

fn click(state: &mut ClientShellState, rect: Rect) -> ClientShellInput {
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x,
        row: rect.y,
        modifiers: KeyModifiers::empty(),
    })])
}

fn entries() -> Vec<ClientSessionEntry> {
    [
        ("default", false),
        ("bukumed", true),
        ("klicker", false),
        ("donny", true),
    ]
    .into_iter()
    .map(|(name, running)| ClientSessionEntry {
        name: name.into(),
        running,
        unavailable: false,
    })
    .collect()
}

fn open_menu(state: &mut ClientShellState) {
    let row = state.hits.session_switcher;
    click(state, row);
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::List]
    );
    assert!(state.receive_session_list(Ok(entries())));
    state.compose(100, 28).expect("frame");
}

fn menu_row(state: &ClientShellState, index: usize) -> Rect {
    state
        .hits
        .session_menu_rows
        .iter()
        .find(|(_, row)| *row == index)
        .map(|(rect, _)| *rect)
        .expect("menu row")
}

#[test]
fn session_row_sits_between_the_title_and_the_search_field() {
    let mut state = shell();
    let frame = state.compose(100, 28).expect("frame");
    let rows = frame_rows(&frame);
    let switcher = state.hits.session_switcher;
    let search = state.hits.space_search;
    assert_eq!(switcher.y, 1);
    assert_eq!(search.y, 2);
    assert!(rows[0].starts_with(" spaces"));
    let sidebar = usize::from(state.hits.sidebar_divider.x);
    let row = rows[1].chars().take(sidebar).collect::<String>();
    assert!(row.starts_with(" ⇄ bukumed ▾"), "{row:?}");
    assert!(!row.contains('…'));
    assert!(rows[2].contains("search spaces"));
    // The list starts below the three header rows.
    assert!(state.hits.workspaces.iter().all(|hit| hit.rect.y >= 3));
}

#[test]
fn clicking_the_session_row_lists_sessions_and_opens_the_dropdown() {
    let mut state = shell();
    open_menu(&mut state);
    let Some(ClientShellOverlay::SessionMenu(menu)) = state.overlay.as_ref() else {
        panic!("session menu should be open");
    };
    // Running sessions first; the current session is highlighted.
    let names = menu
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["bukumed", "donny", "default", "klicker"]);
    assert_eq!(menu.highlighted, 0);
    assert_eq!(menu.len(), 5);
    let frame = state.compose(100, 28).expect("frame");
    let text = frame_rows(&frame).join("\n");
    assert!(text.contains("current"), "{text}");
    assert!(text.contains("running"));
    assert!(text.contains("stopped"));
    assert!(text.contains("+ new session..."));
    assert!(!text.contains('…'));
    // The dropdown opens directly under the row.
    assert_eq!(
        menu_row(&state, 0).y,
        state.hits.session_switcher.y.saturating_add(2)
    );
}

#[test]
fn clicking_the_row_again_closes_the_dropdown() {
    let mut state = shell();
    open_menu(&mut state);
    let row = state.hits.session_switcher;
    click(&mut state, row);
    assert!(state.overlay.is_none());
    assert!(state.take_session_requests().is_empty());
}

#[test]
fn choosing_another_session_requests_a_switch() {
    let mut state = shell();
    open_menu(&mut state);
    let donny = menu_row(&state, 1);
    click(&mut state, donny);
    assert!(state.overlay.is_none());
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::Switch("donny".into())]
    );
}

#[test]
fn choosing_the_shown_session_only_closes_the_dropdown() {
    let mut state = shell();
    open_menu(&mut state);
    let mut outcome = ClientShellInput::default();
    state.activate_session_menu_item(0, &mut outcome);
    assert!(state.overlay.is_none());
    assert!(state.take_session_requests().is_empty());
}

#[test]
fn keyboard_moves_and_chooses_in_the_dropdown() {
    let mut state = shell();
    open_menu(&mut state);
    state.handle_raw_events(vec![
        RawInputEvent::Key(crate::input::TerminalKey::new(
            KeyCode::Down,
            KeyModifiers::empty(),
        )),
        RawInputEvent::Key(crate::input::TerminalKey::new(
            KeyCode::Down,
            KeyModifiers::empty(),
        )),
        RawInputEvent::Key(crate::input::TerminalKey::new(
            KeyCode::Enter,
            KeyModifiers::empty(),
        )),
    ]);
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::Switch("default".into())]
    );
}

#[test]
fn new_session_prompts_for_a_valid_unused_name() {
    let mut state = shell();
    open_menu(&mut state);
    let mut outcome = ClientShellInput::default();
    state.activate_session_menu_item(4, &mut outcome);
    assert!(matches!(
        state.overlay,
        Some(ClientShellOverlay::Rename(ClientRenameOverlay {
            target: ClientRenameTarget::NewSession { .. },
            ..
        }))
    ));
    let type_name = |state: &mut ClientShellState, name: &str| {
        if let Some(ClientShellOverlay::Rename(rename)) = state.overlay.as_mut() {
            rename.input = TextEditor::new(name, false);
        }
        let mut outcome = ClientShellInput::default();
        state.save_rename_overlay(&mut outcome);
    };
    type_name(&mut state, "donny");
    assert!(state.take_session_requests().is_empty());
    assert!(
        matches!(state.overlay, Some(ClientShellOverlay::Rename(_))),
        "an existing name keeps the prompt open"
    );
    assert!(state
        .visible_notice_body()
        .is_some_and(|body| body.contains("already exists")));
    type_name(&mut state, "review-3");
    assert!(state.overlay.is_none());
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::Create("review-3".into())]
    );
}

#[test]
fn new_session_names_follow_the_session_picker_rules() {
    let existing = vec!["default".to_owned()];
    assert!(validate_new_session_name("work", &existing).is_ok());
    assert!(validate_new_session_name("default", &existing).is_err());
    assert!(validate_new_session_name(".hidden", &existing).is_err());
    assert!(validate_new_session_name("has space", &existing).is_err());
    assert!(validate_new_session_name("", &existing).is_err());
}

#[test]
fn switch_session_binding_requests_the_session_list() {
    let mut state = shell();
    let mut outcome = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::SwitchSession),
        &mut outcome,
    );
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::List]
    );
    assert!(state.receive_session_list(Ok(entries())));
    assert!(matches!(
        state.overlay,
        Some(ClientShellOverlay::SessionMenu(_))
    ));
}

#[test]
fn a_late_session_list_does_not_open_an_unrequested_menu() {
    let mut state = shell();
    assert!(!state.receive_session_list(Ok(entries())));
    assert!(state.overlay.is_none());
}

#[test]
fn listing_errors_become_a_notice() {
    let mut state = shell();
    let mut outcome = ClientShellInput::default();
    state.toggle_session_menu(&mut outcome);
    state.receive_session_list(Err("permission denied".into()));
    assert!(state.overlay.is_none());
    assert!(state
        .visible_notice_body()
        .is_some_and(|body| body.contains("permission denied")));
}

#[test]
fn a_connecting_session_stays_out_of_the_sidebar_until_it_is_shown() {
    let mut state = shell();
    let target = ClientEndpointId::LocalSession("donny".into());
    state.add_local_session_endpoint(target.clone());
    let mut donny = snapshot();
    donny.boot_id = "donny-boot".into();
    state.cache_endpoint_snapshot_inactive_for_generation(&target, 2, Box::new(donny));
    state.set_endpoint_status(&target, ClientEndpointStatus::Online);
    // Still the single-session sidebar, presenting the launch session.
    assert_eq!(state.presented_endpoints().len(), 1);
    assert!(!state.multi_endpoint_active());
    state.compose(100, 28).expect("frame");
    assert!(state.hits.machines.is_empty());
    assert_eq!(state.local_session_name(), "bukumed");

    assert!(state.activate_endpoint_projection(&target));
    assert_eq!(state.presented_local_endpoint(), &target);
    assert_eq!(state.local_session_name(), "donny");
    assert_eq!(state.presented_endpoints().len(), 1);
    assert_eq!(state.presented_endpoints()[0].endpoint_id, target);
    state.compose(100, 28).expect("frame");
    // Rows of the shown session target its endpoint, not the launch session.
    assert!(!state.hits.workspaces.is_empty());
    assert!(state
        .hits
        .workspaces
        .iter()
        .all(|hit| hit.endpoint_id == target));

    assert!(state.remove_local_endpoint(&ClientEndpointId::Local));
    assert_eq!(state.local_endpoint_ids(), vec![target.clone()]);
    // The shown session cannot be removed.
    assert!(!state.remove_local_endpoint(&target));
}

#[test]
fn machine_catalog_changes_keep_local_session_endpoints() {
    let mut state = shell();
    let target = ClientEndpointId::LocalSession("donny".into());
    state.add_local_session_endpoint(target.clone());
    let profile = SavedSshEndpoint::new("Build", "build", "main").unwrap();
    state.set_endpoint_catalog(std::slice::from_ref(&profile));
    assert_eq!(
        state.local_endpoint_ids(),
        vec![ClientEndpointId::Local, target.clone()]
    );
    let presented = state
        .presented_endpoints()
        .iter()
        .map(|endpoint| endpoint.endpoint_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        presented,
        vec![ClientEndpointId::Local, ClientEndpointId::Ssh(profile.id)]
    );
}

fn long_entries() -> Vec<ClientSessionEntry> {
    ["bukumed-23-nov", "klicker-23-nov", "donny-gate"]
        .into_iter()
        .map(|name| ClientSessionEntry {
            name: name.into(),
            running: true,
            unavailable: false,
        })
        .collect()
}

fn switch_session_binding(state: &mut ClientShellState) {
    let mut outcome = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::SwitchSession),
        &mut outcome,
    );
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::List]
    );
}

fn session_menu_origin(state: &ClientShellState) -> (u16, u16) {
    let Some(ClientShellOverlay::SessionMenu(menu)) = state.overlay.as_ref() else {
        panic!("session menu should be open");
    };
    (menu.x, menu.y)
}

fn collapsed_shell() -> ClientShellState {
    let mut state = shell();
    state.sidebar_collapsed = true;
    state.compose(100, 28).expect("collapsed frame");
    state
}

#[test]
fn collapsed_sidebar_starts_with_a_session_button() {
    let mut state = collapsed_shell();
    let frame = state.compose(100, 28).expect("frame");
    let rows = frame_rows(&frame);
    let button = state.hits.session_switcher;
    assert_eq!(button.y, 0);
    assert_eq!(button.height, 1);
    let sidebar = state.layout(100, 28).sidebar;
    assert!(button.right() <= sidebar.right());
    let strip = rows[0]
        .chars()
        .take(usize::from(sidebar.width))
        .collect::<String>();
    assert_eq!(strip.trim_end_matches(['│', ' ']).trim(), "⇄", "{strip:?}");
    // Space rows start below the button.
    assert!(!state.hits.workspaces.is_empty());
    assert!(state.hits.workspaces.iter().all(|hit| hit.rect.y >= 1));
}

#[test]
fn collapsed_session_button_opens_the_dropdown_next_to_the_strip() {
    let mut state = collapsed_shell();
    let button = state.hits.session_switcher;
    click(&mut state, button);
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::List]
    );
    assert!(state.receive_session_list(Ok(entries())));
    let sidebar = state.layout(100, 28).sidebar;
    assert_eq!(session_menu_origin(&state), (sidebar.right(), button.y));
    let frame = state.compose(100, 28).expect("frame");
    let text = frame_rows(&frame).join("\n");
    assert!(text.contains("+ new session..."), "{text}");
    // The strip stays visible beside the dropdown.
    assert!(menu_row(&state, 0).x > sidebar.right());
    // Clicking the button again closes it.
    click(&mut state, button);
    assert!(state.overlay.is_none());
}

#[test]
fn switch_session_binding_anchors_next_to_the_collapsed_strip() {
    let mut state = collapsed_shell();
    switch_session_binding(&mut state);
    assert!(state.receive_session_list(Ok(entries())));
    let sidebar = state.layout(100, 28).sidebar;
    assert_eq!(session_menu_origin(&state), (sidebar.right(), 0));
}

#[test]
fn collapsed_multi_machine_sidebar_has_the_session_button_too() {
    let mut state = shell();
    let profile = SavedSshEndpoint::new("Build", "build", "main").unwrap();
    state.set_endpoint_catalog(std::slice::from_ref(&profile));
    state.sidebar_collapsed = true;
    state.compose(100, 28).expect("frame");
    assert!(!state.hits.machines.is_empty());
    let button = state.hits.session_switcher;
    assert_eq!((button.y, button.height), (0, 1));
    assert!(state.hits.machines.iter().all(|hit| hit.rect.y >= 1));
    switch_session_binding(&mut state);
    assert!(state.receive_session_list(Ok(entries())));
    let sidebar = state.layout(100, 28).sidebar;
    assert_eq!(session_menu_origin(&state), (sidebar.right(), 0));
}

fn mobile_shell(cols: u16) -> ClientShellState {
    let mut state = shell();
    state.mode = ClientShellMode::Navigate;
    state.compose(cols, 30).expect("mobile switcher");
    state
}

fn mobile_session_target(state: &ClientShellState) -> Rect {
    state
        .hits
        .mobile_targets
        .iter()
        .find_map(|(rect, target)| (*target == ClientMobileTarget::Session).then_some(*rect))
        .expect("mobile session row")
}

#[test]
fn mobile_switcher_shows_the_session_row_above_the_spaces_list() {
    let mut state = mobile_shell(44);
    let frame = state.compose(44, 30).expect("frame");
    let rows = frame_rows(&frame);
    let session = mobile_session_target(&state);
    let new_workspace = state
        .hits
        .mobile_targets
        .iter()
        .find_map(|(rect, target)| (*target == ClientMobileTarget::NewWorkspace).then_some(*rect))
        .expect("new workspace row");
    assert_eq!(session.y + 1, new_workspace.y);
    assert!(rows[usize::from(session.y) - 1].contains("spaces"));
    let row = &rows[usize::from(session.y)];
    assert!(row.contains("⇄ bukumed ▾"), "{row:?}");
    assert!(!row.contains('…'));
}

#[test]
fn mobile_session_row_clips_a_long_name_and_keeps_the_caret() {
    let mut state = shell();
    state.set_home_session_name("a-very-long-session-name-for-a-phone");
    state.mode = ClientShellMode::Navigate;
    let frame = state.compose(24, 30).expect("narrow mobile");
    let session = mobile_session_target(&state);
    let row = frame_rows(&frame)[usize::from(session.y)].clone();
    assert!(row.contains('⇄'), "{row:?}");
    assert!(row.trim_end().ends_with('▾'), "{row:?}");
    assert!(!row.contains('…'));
}

#[test]
fn tapping_the_mobile_session_row_opens_the_dropdown_under_it() {
    let mut state = mobile_shell(44);
    let session = mobile_session_target(&state);
    click(&mut state, session);
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::List]
    );
    assert!(state.receive_session_list(Ok(entries())));
    assert_eq!(session_menu_origin(&state), (session.x, session.bottom()));
    assert_eq!(state.mode, ClientShellMode::Navigate);
    let frame = state.compose(44, 30).expect("frame");
    let text = frame_rows(&frame).join("\n");
    // The switcher stays behind the dropdown.
    assert!(text.contains("⇄ bukumed ▴"), "{text}");
    assert!(text.contains("settings"), "{text}");
    assert!(text.contains("+ new session..."), "{text}");
    let donny = menu_row(&state, 1);
    assert!(donny.right() <= 44);
    click(&mut state, donny);
    assert_eq!(
        state.take_session_requests(),
        vec![ClientSessionRequest::Switch("donny".into())]
    );
}

#[test]
fn dismissing_the_mobile_dropdown_returns_to_the_switcher() {
    let mut state = mobile_shell(44);
    let session = mobile_session_target(&state);
    click(&mut state, session);
    state.take_session_requests();
    assert!(state.receive_session_list(Ok(entries())));
    state.compose(44, 30).expect("frame");
    click(&mut state, Rect::new(2, 28, 1, 1));
    assert!(state.overlay.is_none());
    assert_eq!(state.mode, ClientShellMode::Navigate);
    state.compose(44, 30).expect("frame");
    mobile_session_target(&state);
}

#[test]
fn mobile_dropdown_fits_a_narrow_screen() {
    let mut state = mobile_shell(24);
    let session = mobile_session_target(&state);
    click(&mut state, session);
    state.take_session_requests();
    assert!(state.receive_session_list(Ok(long_entries())));
    let frame = state.compose(24, 30).expect("frame");
    let rows = frame_rows(&frame);
    for index in 0..4 {
        let row = menu_row(&state, index);
        assert!(row.x >= 1 && row.right() <= 23, "{row:?}");
    }
    let text = rows.join("\n");
    // Names stay whole; the status column gives way first.
    for name in ["bukumed-23-nov", "klicker-23-nov", "donny-gate"] {
        assert!(text.contains(name), "{text}");
    }
    assert!(!text.contains('…'));
}

#[test]
fn switch_session_binding_on_mobile_anchors_under_the_header() {
    let mut state = shell();
    state.compose(44, 30).expect("mobile terminal");
    switch_session_binding(&mut state);
    assert!(state.receive_session_list(Ok(entries())));
    let header = state.layout(44, 30).mobile_header;
    assert_eq!(session_menu_origin(&state), (header.x, header.bottom()));
    let frame = state.compose(44, 30).expect("frame");
    assert!(frame_rows(&frame).join("\n").contains("+ new session..."));
}
