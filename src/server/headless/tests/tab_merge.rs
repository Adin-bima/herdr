use super::*;
use crate::api::schema::{
    Method, PaneLayoutParams, PaneLayoutSnapshot, PaneMoveDestination, PaneMoveParams,
    ResponseResult, SplitDirection, SuccessResponse,
};

fn request(server: &mut HeadlessServer, method: Method) -> ResponseResult {
    let (respond_to, response_rx) = std::sync::mpsc::channel();
    server.handle_api_request_with_shutdown_check(crate::api::ApiRequestMessage {
        request: crate::api::schema::Request {
            id: "tab-merge".into(),
            method,
        },
        respond_to,
        response_write_complete: None,
    });
    let response = response_rx.recv().expect("api response");
    serde_json::from_str::<SuccessResponse>(&response)
        .unwrap_or_else(|_| panic!("request failed: {response}"))
        .result
}

fn layout(server: &mut HeadlessServer, pane_id: String) -> PaneLayoutSnapshot {
    match request(
        server,
        Method::PaneLayout(PaneLayoutParams {
            pane_id: Some(pane_id),
        }),
    ) {
        ResponseResult::PaneLayout { layout } => layout,
        other => panic!("expected layout, got {other:?}"),
    }
}

#[tokio::test]
async fn merge_steps_rebuild_source_layout_in_target_tab() {
    use ratatui::layout::Direction;

    let mut server = test_headless_server();
    let mut workspace = crate::workspace::Workspace::test_new("space");
    workspace.test_add_tab(Some("source"));
    workspace.switch_tab(1);
    workspace.test_split(Direction::Horizontal);
    workspace.test_split(Direction::Vertical);
    workspace.switch_tab(0);
    server.app.state.workspaces = vec![workspace];
    server.app.state.ensure_test_terminals();
    server.app.state.active = Some(0);
    server.app.state.selected = 0;
    server.app.state.mode = crate::app::Mode::Terminal;

    let source_tab = &server.app.state.workspaces[0].tabs[1];
    let terminals = source_tab
        .layout
        .pane_ids()
        .into_iter()
        .map(|pane| (pane, source_tab.terminal_id(pane).unwrap().clone()))
        .collect::<Vec<_>>();
    let target_root = server.app.state.workspaces[0].tabs[0].root_pane;
    let target_tab_id = server.app.public_tab_id(0, 0).unwrap();
    let source_pane_id = server.app.public_pane_id(0, terminals[0].0).unwrap();

    let source_layout = layout(&mut server, source_pane_id);
    let steps = crate::client::tab_merge_steps(&source_layout).expect("steps");
    assert_eq!(steps.len(), 3);
    for step in steps {
        match request(
            &mut server,
            Method::PaneMove(PaneMoveParams {
                pane_id: step.pane_id,
                destination: PaneMoveDestination::Tab {
                    tab_id: target_tab_id.clone(),
                    target_pane_id: step.target_pane_id,
                    split: step.split,
                    ratio: step.ratio,
                },
                focus: true,
            }),
        ) {
            ResponseResult::PaneMove { move_result } => assert!(move_result.changed),
            other => panic!("expected move, got {other:?}"),
        }
    }

    let workspace = &server.app.state.workspaces[0];
    assert_eq!(workspace.tabs.len(), 1, "the empty source tab is removed");
    let target = &workspace.tabs[0];
    let mut expected_order = vec![target_root];
    expected_order.extend(terminals.iter().map(|(pane, _)| *pane));
    assert_eq!(target.layout.pane_ids(), expected_order);
    for (pane, terminal) in &terminals {
        assert_eq!(target.terminal_id(*pane), Some(terminal), "terminal kept");
    }
    let target_pane_id = server.app.public_pane_id(0, target_root).unwrap();
    let merged = layout(&mut server, target_pane_id);
    let splits = merged
        .splits
        .iter()
        .map(|split| (split.id.as_str(), split.direction.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        splits,
        vec![
            ("split_0_root", SplitDirection::Right),
            ("split_1_1", SplitDirection::Right),
            ("split_2_11", SplitDirection::Down),
        ]
    );
    server.app.state.assert_invariants_for_test();
    shutdown_test_runtimes(&mut server);
}
