use super::*;
use crate::api::schema::{Method, PaneZoomMode, ResponseResult, SplitDirection};

fn merge_state() -> ClientShellState {
    merge_state_with(|_| {})
}

fn merge_state_with(edit: impl FnOnce(&mut ClientShellSnapshot)) -> ClientShellState {
    let mut projected = snapshot();
    let mut tab = projected.tabs[0].clone();
    tab.tab_id = "tab_2".into();
    tab.number = 2;
    tab.label = "2".into();
    tab.focused = false;
    projected.tabs.push(tab);
    for pane_id in ["pane_2", "pane_3"] {
        let mut pane = projected.panes[0].clone();
        pane.pane_id = pane_id.into();
        pane.tab_id = "tab_2".into();
        pane.focused = false;
        projected.panes.push(pane);
    }
    edit(&mut projected);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 24).unwrap();
    state
}

fn endpoint_requests(actions: &[ClientShellAction]) -> Vec<&crate::api::schema::Request> {
    actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => Some(request.as_ref()),
            _ => None,
        })
        .collect()
}

fn begin(state: &mut ClientShellState) -> ClientShellInput {
    let mut outcome = ClientShellInput::default();
    state.begin_tab_merge("tab_2", "tab_1", &mut outcome);
    outcome
}

fn source_layout() -> ResponseResult {
    ResponseResult::PaneLayout {
        layout: serde_json::from_value(serde_json::json!({
            "workspace_id": "ws_1",
            "tab_id": "tab_2",
            "zoomed": false,
            "area": {"x": 0, "y": 0, "width": 80, "height": 24},
            "focused_pane_id": "pane_3",
            "panes": [
                {"pane_id": "pane_2", "focused": false, "rect": {"x": 0, "y": 0, "width": 40, "height": 24}},
                {"pane_id": "pane_3", "focused": true, "rect": {"x": 40, "y": 0, "width": 40, "height": 24}}
            ],
            "splits": [
                {"id": "split_0_root", "direction": "down", "ratio": 0.25,
                 "rect": {"x": 0, "y": 0, "width": 80, "height": 24}}
            ]
        }))
        .unwrap(),
    }
}

fn moved(pane_id: &str, changed: bool) -> ResponseResult {
    let layout = serde_json::json!({
        "workspace_id": "ws_1",
        "tab_id": "tab_1",
        "zoomed": false,
        "area": {"x": 0, "y": 0, "width": 80, "height": 24},
        "focused_pane_id": pane_id,
        "panes": [],
        "splits": []
    });
    let mut value = serde_json::json!({
        "changed": changed,
        "previous_pane_id": pane_id,
        "previous_workspace_id": "ws_1",
        "previous_tab_id": "tab_2",
        "pane": {
            "pane_id": pane_id,
            "terminal_id": "term",
            "workspace_id": "ws_1",
            "tab_id": "tab_1",
            "focused": true,
            "agent_status": "idle",
            "revision": 1
        },
        "target_layout": layout,
        "focused_pane_id": pane_id
    });
    if !changed {
        value["reason"] = "zoomed_tab".into();
    }
    ResponseResult::PaneMove {
        move_result: serde_json::from_value(value).unwrap(),
    }
}

fn answer(
    state: &mut ClientShellState,
    request: &crate::api::schema::Request,
    result: Result<ResponseResult, ClientShellEndpointError>,
) -> Vec<ClientShellAction> {
    state
        .handle_endpoint_result("boot-1", &request.id, result)
        .1
}

#[test]
fn begin_sends_layout_request_for_source_tab() {
    let mut state = merge_state();
    let outcome = begin(&mut state);
    let requests = endpoint_requests(&outcome.actions);
    assert!(matches!(
        requests.as_slice(),
        [request] if matches!(&request.method, Method::PaneLayout(params)
            if params.pane_id.as_deref() == Some("pane_2"))
    ));
}

#[test]
fn zoomed_tabs_are_unzoomed_first() {
    let mut state = merge_state();
    let mut projected = state.snapshot.as_deref().unwrap().clone();
    projected.tabs[0].zoomed = true;
    projected.tabs[1].zoomed = true;
    projected.revision += 1;
    state.set_snapshot(Box::new(projected));
    let outcome = begin(&mut state);
    let methods = endpoint_requests(&outcome.actions)
        .into_iter()
        .map(|request| &request.method)
        .collect::<Vec<_>>();
    assert!(matches!(
        methods.as_slice(),
        [
            Method::PaneZoom(first),
            Method::PaneZoom(second),
            Method::PaneLayout(_),
        ] if first.mode == PaneZoomMode::Off
            && second.mode == PaneZoomMode::Off
            && first.pane_id.as_deref() == Some("pane_2")
            && second.pane_id.as_deref() == Some("pane_1")
    ));
}

#[test]
fn missing_or_same_tab_sends_nothing() {
    let mut state = merge_state();
    for (source, target) in [("tab_9", "tab_1"), ("tab_2", "tab_9"), ("tab_2", "tab_2")] {
        let mut outcome = ClientShellInput::default();
        state.begin_tab_merge(source, target, &mut outcome);
        assert!(
            endpoint_requests(&outcome.actions).is_empty(),
            "{source} {target}"
        );
    }
}

#[test]
fn merge_chains_moves_then_focuses_source_focused_pane() {
    let mut state = merge_state();
    let outcome = begin(&mut state);
    let layout_request = endpoint_requests(&outcome.actions)[0].clone();

    let actions = answer(&mut state, &layout_request, Ok(source_layout()));
    let requests = endpoint_requests(&actions);
    let [first] = requests.as_slice() else {
        panic!("expected the first move, got {requests:?}");
    };
    let Method::PaneMove(params) = &first.method else {
        panic!("expected pane.move");
    };
    assert_eq!(params.pane_id, "pane_2");
    assert!(params.focus);
    assert!(matches!(
        &params.destination,
        crate::api::schema::PaneMoveDestination::Tab {
            tab_id,
            target_pane_id: None,
            split: SplitDirection::Right,
            ratio: None,
        } if tab_id == "tab_1"
    ));
    let first = (*first).clone();

    let actions = answer(&mut state, &first, Ok(moved("pane_2", true)));
    let requests = endpoint_requests(&actions);
    let [second] = requests.as_slice() else {
        panic!("expected the second move");
    };
    let Method::PaneMove(params) = &second.method else {
        panic!("expected pane.move");
    };
    assert_eq!(params.pane_id, "pane_3");
    assert!(matches!(
        &params.destination,
        crate::api::schema::PaneMoveDestination::Tab {
            target_pane_id: Some(target),
            split: SplitDirection::Down,
            ratio: Some(ratio),
            ..
        } if target == "pane_2" && (*ratio - 0.25).abs() < f32::EPSILON
    ));
    let second = (*second).clone();

    let actions = answer(&mut state, &second, Ok(moved("pane_3", true)));
    assert!(matches!(
        endpoint_requests(&actions).as_slice(),
        [request] if matches!(&request.method, Method::PaneFocus(target) if target.pane_id == "pane_3")
    ));
    assert!(state.visible_endpoint_notice.is_none());
}

fn assert_stopped_notice(state: &ClientShellState, partly: bool) {
    let notice = state
        .visible_endpoint_notice
        .as_ref()
        .expect("merge failure notice");
    assert_eq!(notice.title, "Merge stopped");
    assert!(notice.body.contains("\"Tab 2\""), "{}", notice.body);
    assert_eq!(
        notice.body.contains("only partly"),
        partly,
        "{}",
        notice.body
    );
}

#[test]
fn move_error_stops_with_notice_naming_tab() {
    let mut state = merge_state();
    let outcome = begin(&mut state);
    let layout_request = endpoint_requests(&outcome.actions)[0].clone();
    let actions = answer(&mut state, &layout_request, Ok(source_layout()));
    let first = endpoint_requests(&actions)[0].clone();
    let actions = answer(&mut state, &first, Ok(moved("pane_2", true)));
    let second = endpoint_requests(&actions)[0].clone();

    let actions = answer(
        &mut state,
        &second,
        Err(ClientShellEndpointError {
            code: Some("pane_move_failed".into()),
            message: "target pane could not be split".into(),
        }),
    );
    assert!(endpoint_requests(&actions).is_empty());
    assert!(state.pending_requests.is_empty());
    assert_stopped_notice(&state, true);
}

#[test]
fn unchanged_move_is_failure() {
    let mut state = merge_state();
    let outcome = begin(&mut state);
    let layout_request = endpoint_requests(&outcome.actions)[0].clone();
    let actions = answer(&mut state, &layout_request, Ok(source_layout()));
    let first = endpoint_requests(&actions)[0].clone();

    let actions = answer(&mut state, &first, Ok(moved("pane_2", false)));
    assert!(endpoint_requests(&actions).is_empty());
    assert_stopped_notice(&state, false);
}

#[test]
fn layout_error_stops_before_any_move() {
    let mut state = merge_state();
    let outcome = begin(&mut state);
    let layout_request = endpoint_requests(&outcome.actions)[0].clone();
    let actions = answer(
        &mut state,
        &layout_request,
        Err(ClientShellEndpointError {
            code: Some("pane_not_found".into()),
            message: "pane not found".into(),
        }),
    );
    assert!(endpoint_requests(&actions).is_empty());
    assert_stopped_notice(&state, false);
}

#[test]
fn stale_boot_drops_chain() {
    let mut state = merge_state();
    let outcome = begin(&mut state);
    let layout_request = endpoint_requests(&outcome.actions)[0].clone();
    let (_, actions) =
        state.handle_endpoint_result("boot-2", &layout_request.id, Ok(source_layout()));
    assert!(actions.is_empty());
    assert!(state.visible_endpoint_notice.is_none());
}

fn menu_labels(state: &ClientShellState) -> Vec<String> {
    let Some(ClientShellOverlay::ContextMenu(menu)) = state.overlay.as_ref() else {
        panic!("expected a context menu");
    };
    menu.items()
        .into_iter()
        .map(|item| item.label.into_owned())
        .collect()
}

fn click_menu_row(state: &mut ClientShellState, row: usize) -> ClientShellInput {
    state.compose(106, 24).unwrap();
    let rect = state.hits.context_menu_rows[row].0;
    state.handle_raw_events(vec![crate::raw_input::RawInputEvent::Mouse(MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: rect.x,
        row: rect.y,
        modifiers: KeyModifiers::empty(),
    })])
}

#[test]
fn tab_menu_hides_merge_with_one_tab() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.open_tab_context_menu("tab_1".into(), 30, 1);
    assert_eq!(menu_labels(&state), ["New tab", "Rename", "Close"]);
}

#[test]
fn tab_menu_shows_merge_with_two_tabs() {
    let mut state = merge_state();
    state.open_tab_context_menu("tab_1".into(), 30, 1);
    assert_eq!(
        menu_labels(&state),
        ["New tab", "Rename", "Close", "Merge into tab ▸"]
    );
}

#[test]
fn merge_submenu_lists_other_tabs_of_the_space() {
    let mut state = merge_state_with(|projected| {
        let mut custom = projected.tabs[1].clone();
        custom.tab_id = "tab_3".into();
        custom.number = 3;
        custom.label = "build".into();
        custom.custom_label = true;
        projected.tabs.push(custom);
        let mut other_space = projected.tabs[1].clone();
        other_space.tab_id = "tab_other".into();
        other_space.workspace_id = "ws_2".into();
        projected.tabs.push(other_space);
        let mut second_space = projected.workspaces[0].clone();
        second_space.workspace_id = "ws_2".into();
        second_space.active_tab_id = "tab_other".into();
        second_space.number = 2;
        second_space.focused = false;
        projected.workspaces.push(second_space);
    });

    state.open_tab_context_menu("tab_1".into(), 30, 1);
    let outcome = click_menu_row(&mut state, 3);
    assert!(
        endpoint_requests(&outcome.actions).is_empty(),
        "opening the picker sends nothing"
    );
    assert_eq!(menu_labels(&state), ["Tab 2", "3: build"]);
}

#[test]
fn picking_a_merge_target_starts_the_merge() {
    let mut state = merge_state();
    state.open_tab_context_menu("tab_1".into(), 30, 1);
    click_menu_row(&mut state, 3);
    let outcome = click_menu_row(&mut state, 0);
    assert!(state.overlay.is_none());
    let requests = endpoint_requests(&outcome.actions);
    assert!(matches!(
        requests.as_slice(),
        [request] if matches!(&request.method, Method::PaneLayout(params)
            if params.pane_id.as_deref() == Some("pane_1"))
    ));
}

fn press_merge_tab(state: &mut ClientShellState) -> ClientShellInput {
    let mut outcome = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::MergeTab),
        &mut outcome,
    );
    outcome
}

#[test]
fn merge_tab_binding_opens_picker_for_focused_tab() {
    let mut state = merge_state();
    let outcome = press_merge_tab(&mut state);
    assert!(outcome.repaint);
    assert!(matches!(
        state.overlay.as_ref(),
        Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Tab { tab_id, picking_merge: true, .. },
            ..
        })) if tab_id == "tab_1"
    ));
    assert_eq!(menu_labels(&state), ["Tab 2"]);
}

#[test]
fn merge_tab_binding_does_nothing_with_one_tab() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    press_merge_tab(&mut state);
    assert!(state.overlay.is_none());
}

#[test]
fn merge_tab_is_listed_in_keybind_help() {
    let mut config = Config::default();
    config.keys.merge_tab = crate::config::BindingConfig::one("prefix+m");
    let keybinds = config.keybinds();
    let groups = crate::input::keybind_help_groups(&keybinds, &[]);
    assert!(groups
        .iter()
        .flat_map(|(_, entries)| entries.iter())
        .any(|(key, label)| label == "merge tab" && key.contains('m')));
}
