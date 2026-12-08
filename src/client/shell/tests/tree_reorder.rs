use super::*;
use crate::api::schema::Method;
use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};

/// ws_1 (ws_3, ws_4), ws_2 in tree mode.
fn tree_state() -> ClientShellState {
    let mut projected = snapshot();
    projected.workspaces = (1..=4)
        .map(|number| {
            let mut workspace = projected.workspaces[0].clone();
            workspace.workspace_id = format!("ws_{number}");
            workspace.number = number;
            workspace.label = format!("space-{number}");
            workspace.focused = number == 1;
            workspace
        })
        .collect();
    for child in ["ws_3", "ws_4"] {
        projected
            .workspace_parents
            .insert(child.into(), "ws_1".into());
    }
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.space_list_mode = super::space_list::SpaceListMode::Tree;
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 30).unwrap();
    let order = state
        .hits
        .workspaces
        .iter()
        .map(|hit| hit.workspace_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(order, ["ws_1", "ws_3", "ws_4", "ws_2"]);
    state
}

fn rect_of(state: &ClientShellState, workspace_id: &str) -> Rect {
    state
        .hits
        .workspaces
        .iter()
        .find(|hit| hit.workspace_id == workspace_id)
        .unwrap()
        .rect
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> RawInputEvent {
    RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::empty(),
    })
}

/// Drags `source` to `row` and returns the request sent on release.
fn drag_to(state: &mut ClientShellState, source: &str, row: u16) -> Option<Method> {
    let from = rect_of(state, source);
    let column = from.x + 2;
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Down(MouseButton::Left),
        column,
        from.y,
    )]);
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Drag(MouseButton::Left),
        column,
        row,
    )]);
    assert!(
        matches!(state.chrome_drag, Some(ClientChromeDrag::Workspace { .. })),
        "dragging {source} in tree mode starts a workspace drag"
    );
    let release = state.handle_raw_events(vec![mouse(
        MouseEventKind::Up(MouseButton::Left),
        column,
        row,
    )]);
    release.actions.into_iter().find_map(|action| match action {
        ClientShellAction::Endpoint { request, .. } => Some(request.method),
        _ => None,
    })
}

fn move_block(method: Option<Method>) -> (Vec<String>, Option<String>) {
    match method {
        Some(Method::WorkspaceMoveBlock(params)) => {
            (params.workspace_ids, params.before_workspace_id)
        }
        other => panic!("expected workspace move block, got {other:?}"),
    }
}

#[test]
fn tree_mode_reorders_children_within_their_parent() {
    let mut state = tree_state();
    let row = rect_of(&state, "ws_3").y.saturating_sub(1);
    let (ids, before) = move_block(drag_to(&mut state, "ws_4", row));
    assert_eq!(ids, ["ws_4"]);
    assert_eq!(before.as_deref(), Some("ws_3"));
}

#[test]
fn tree_mode_child_dropped_among_roots_stays_in_its_parent() {
    let mut state = tree_state();
    let row = rect_of(&state, "ws_2").bottom();
    let (ids, before) = move_block(drag_to(&mut state, "ws_3", row));
    assert_eq!(ids, ["ws_3"]);
    // After its last sibling ws_4: nothing follows ws_4 in snapshot order.
    assert_eq!(before, None);
}

#[test]
fn tree_mode_reorders_roots_only_among_roots() {
    let mut state = tree_state();
    // A row inside ws_1's children still targets a root slot.
    let row = rect_of(&state, "ws_3").y;
    let (ids, before) = move_block(drag_to(&mut state, "ws_2", row));
    assert_eq!(ids, ["ws_2"]);
    assert_eq!(before.as_deref(), Some("ws_1"));
}

#[test]
fn tree_mode_root_moved_after_last_root_keeps_snapshot_order_minimal() {
    let mut state = tree_state();
    let row = rect_of(&state, "ws_2").bottom();
    let (ids, before) = move_block(drag_to(&mut state, "ws_1", row));
    assert_eq!(ids, ["ws_1"]);
    // Right after ws_2 in snapshot order, so ws_3 and ws_4 keep their places.
    assert_eq!(before.as_deref(), Some("ws_3"));
}

#[test]
fn tree_mode_drop_in_place_sends_nothing() {
    let mut state = tree_state();
    let row = rect_of(&state, "ws_4").y.saturating_sub(1);
    assert!(drag_to(&mut state, "ws_3", row).is_none());
}
