use super::*;
use crate::client::endpoint::{ClientEndpointId, ClientEndpointStatus};
use crate::client::shell::agent_tree::{agent_panel_entries, AgentPanelEntry, AgentPanelMode};

fn agent(pane_id: &str, workspace_id: &str, name: &str) -> ClientShellAgent {
    ClientShellAgent {
        pane_id: pane_id.into(),
        workspace_id: workspace_id.into(),
        tab_id: "tab_1".into(),
        name: Some(name.into()),
        display_agent: None,
        agent: None,
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Idle,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: false,
    }
}

/// w12 -> w21 -> w24 and w12 -> w22, one agent per space, agents listed in
/// reverse so the tree order cannot come from the snapshot order.
fn wave_snapshot() -> ClientShellSnapshot {
    let mut projected = snapshot();
    let template = projected.workspaces[0].clone();
    projected.workspaces = [12, 21, 22, 24]
        .into_iter()
        .map(|number| {
            let mut workspace = template.clone();
            workspace.workspace_id = format!("ws_{number}");
            workspace.number = number;
            workspace.label = format!("space-{number}");
            workspace.focused = number == 12;
            workspace
        })
        .collect();
    for (child, parent) in [("ws_21", "ws_12"), ("ws_24", "ws_21"), ("ws_22", "ws_12")] {
        projected
            .workspace_parents
            .insert(child.into(), parent.into());
    }
    projected.agents = vec![
        agent("pane_24", "ws_24", "sub"),
        agent("pane_22", "ws_22", "worker-b"),
        agent("pane_21", "ws_21", "worker-a"),
        agent("pane_12", "ws_12", "orch"),
    ];
    projected
}

fn tree(snapshot: &ClientShellSnapshot, collapsed: &HashSet<String>) -> Vec<AgentPanelEntry> {
    agent_panel_entries(
        snapshot,
        AgentPanelMode::Tree,
        crate::config::AgentPanelSortConfig::Spaces,
        None,
        collapsed,
    )
}

fn ids(entries: &[AgentPanelEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.pane_id.as_str()).collect()
}

fn depths(entries: &[AgentPanelEntry]) -> Vec<u8> {
    entries.iter().map(|entry| entry.shape.depth).collect()
}

fn panel_state(projected: ClientShellSnapshot, mode: AgentPanelMode) -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.agent_panel_mode = mode;
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(100, 60).unwrap();
    state
}

fn click(state: &mut ClientShellState, rect: Rect) -> ClientShellInput {
    assert!(rect.width > 0, "nothing to click");
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x,
        row: rect.y,
        modifiers: KeyModifiers::empty(),
    })])
}

fn agent_hits(state: &mut ClientShellState) -> Vec<String> {
    state.compose(100, 60).unwrap();
    state
        .hits
        .agents
        .iter()
        .map(|(_, pane_id)| pane_id.clone())
        .collect()
}

fn type_text(state: &mut ClientShellState, text: &str) {
    for byte in text.bytes() {
        state.handle_input_bytes(&[byte]);
    }
}

fn focused_pane(outcome: &ClientShellInput) -> Option<&str> {
    outcome.actions.iter().find_map(|action| match action {
        ClientShellAction::Endpoint { request, .. } => match &request.method {
            crate::api::schema::Method::PaneFocus(target) => Some(target.pane_id.as_str()),
            _ => None,
        },
        _ => None,
    })
}

#[test]
fn tree_nests_agents_like_the_space_tree() {
    let entries = tree(&wave_snapshot(), &HashSet::new());
    assert_eq!(ids(&entries), ["pane_12", "pane_21", "pane_24", "pane_22"]);
    assert_eq!(depths(&entries), [0, 1, 2, 1]);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.shape.tree_toggle)
            .collect::<Vec<_>>(),
        [Some(false), Some(false), None, None]
    );
    assert!(!entries[1].shape.last_child);
    assert!(entries[2].shape.last_child);
    assert_eq!(entries[2].shape.guides & 1, 1, "w21 has a later sibling");
    assert!(entries[3].shape.last_child);
}

#[test]
fn spaces_without_agents_pass_their_descendants_to_the_nearest_agent() {
    let mut projected = wave_snapshot();
    projected.agents.retain(|agent| agent.pane_id != "pane_21");
    let entries = tree(&projected, &HashSet::new());
    assert_eq!(ids(&entries), ["pane_12", "pane_24", "pane_22"]);
    assert_eq!(depths(&entries), [0, 1, 1]);

    projected.agents.retain(|agent| agent.pane_id != "pane_12");
    let entries = tree(&projected, &HashSet::new());
    assert_eq!(ids(&entries), ["pane_24", "pane_22"]);
    assert_eq!(depths(&entries), [0, 0], "no agent is orphaned");
}

#[test]
fn agents_of_one_space_are_siblings_and_children_hang_under_the_last() {
    let mut projected = wave_snapshot();
    projected.agents.push(agent("pane_12b", "ws_12", "orch-2"));
    let entries = tree(&projected, &HashSet::new());
    assert_eq!(
        ids(&entries),
        ["pane_12", "pane_12b", "pane_21", "pane_24", "pane_22"]
    );
    assert_eq!(depths(&entries), [0, 0, 1, 2, 1]);
    assert_eq!(entries[0].shape.tree_toggle, None);
    assert_eq!(entries[1].shape.tree_toggle, Some(false));
}

#[test]
fn collapsed_row_hides_descendants_and_shows_their_most_urgent_status() {
    let mut projected = wave_snapshot();
    projected.agents[0].agent_status = AgentStatus::Blocked;
    let collapsed = HashSet::from(["pane_12".to_owned()]);
    let entries = tree(&projected, &collapsed);
    assert_eq!(ids(&entries), ["pane_12"]);
    assert_eq!(entries[0].shape.tree_toggle, Some(true));
    assert_eq!(entries[0].status, AgentStatus::Blocked);
    let expanded = tree(&projected, &HashSet::new());
    assert_eq!(expanded[0].status, AgentStatus::Idle);
}

#[test]
fn tree_mode_renders_guides_and_toggle_click_collapses() {
    let mut state = panel_state(wave_snapshot(), AgentPanelMode::Tree);
    let frame = state.compose(100, 60).unwrap();
    let text = frame_rows(&frame).join("\n");
    assert!(text.contains("├─"), "{text}");
    assert!(text.contains("└─"), "{text}");
    assert_eq!(
        agent_hits(&mut state),
        ["pane_12", "pane_21", "pane_24", "pane_22"]
    );
    let toggle = state
        .hits
        .agent_tree_toggles
        .iter()
        .find(|(_, pane_id)| pane_id == "pane_12")
        .map(|(rect, _)| *rect)
        .expect("parent row toggle");
    let outcome = click(&mut state, toggle);
    assert!(
        outcome.actions.is_empty(),
        "toggle does not focus the agent"
    );
    assert!(state.agent_tree_collapsed.contains("pane_12"));
    assert_eq!(agent_hits(&mut state), ["pane_12"]);
    let toggle = state.hits.agent_tree_toggles[0].0;
    click(&mut state, toggle);
    assert_eq!(agent_hits(&mut state).len(), 4);
}

#[test]
fn list_mode_keeps_the_existing_order() {
    let projected = wave_snapshot();
    for sort in [
        crate::config::AgentPanelSortConfig::Spaces,
        crate::config::AgentPanelSortConfig::Priority,
    ] {
        let entries = agent_panel_entries(
            &projected,
            AgentPanelMode::List,
            sort,
            None,
            &HashSet::new(),
        );
        assert_eq!(
            ids(&entries),
            super::agent_sidebar::ordered_agent_pane_ids(&projected, sort)
        );
        assert!(entries
            .iter()
            .all(|entry| entry.shape.depth == 0 && entry.shape.tree_toggle.is_none()));
    }
    let mut state = panel_state(projected, AgentPanelMode::List);
    assert_eq!(
        agent_hits(&mut state),
        ["pane_24", "pane_22", "pane_21", "pane_12"]
    );
}

#[test]
fn header_toggle_switches_only_the_agent_panel_and_persists() {
    let path = std::env::temp_dir().join(format!(
        "herdr-agent-panel-mode-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(wave_snapshot()));
    state.set_pane_surface(surface());
    let frame = state.compose(100, 60).unwrap();
    assert!(frame_rows(&frame).join("\n").contains("▾ list"));
    let toggle = state.hits.agent_mode_toggle;
    assert_ne!(toggle, state.hits.space_mode_toggle);
    click(&mut state, toggle);
    assert_eq!(state.agent_panel_mode, AgentPanelMode::Tree);
    assert_eq!(
        state.space_list_mode,
        super::space_list::SpaceListMode::List,
        "space list mode is independent"
    );

    let reloaded = ClientShellState::new(
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone()),
    );
    assert_eq!(reloaded.agent_panel_mode, AgentPanelMode::Tree);
    assert!(reloaded.agent_panel_mode_manual);
    assert_eq!(
        reloaded.space_list_mode,
        super::space_list::SpaceListMode::List
    );
    std::fs::remove_file(path).expect("remove agent panel preferences");
}

#[test]
fn agent_panel_mode_preference_round_trips() {
    let preferences: super::preferences::ClientChromePreferences =
        serde_json::from_str(r#"{"agent_panel_mode":"tree"}"#).unwrap();
    assert_eq!(preferences.agent_panel_mode, Some(AgentPanelMode::Tree));
    assert_eq!(preferences.space_list_mode, None);
    let preferences: super::preferences::ClientChromePreferences =
        serde_json::from_str("{}").unwrap();
    assert_eq!(preferences.agent_panel_mode, None);
}

#[test]
fn search_field_is_visible_and_click_opens_it_from_terminal_mode() {
    let mut state = panel_state(wave_snapshot(), AgentPanelMode::List);
    assert_eq!(state.mode, ClientShellMode::Terminal);
    let frame = state.compose(100, 60).unwrap();
    let text = frame_rows(&frame).join("\n");
    assert!(text.contains("search agents"), "{text}");
    assert!(!text.contains('…'));
    let hit = state.hits.agent_search;
    assert!(hit.width > 1);
    assert!(hit.y > state.hits.space_search.y);
    click(&mut state, hit);
    assert_eq!(state.mode, ClientShellMode::Navigate);
    assert!(state.agent_search.is_some());
    assert!(state.space_search.is_none());
}

#[test]
fn search_filters_by_name_space_label_and_number_then_enter_focuses() {
    let mut state = panel_state(wave_snapshot(), AgentPanelMode::List);
    let hit = state.hits.agent_search;
    click(&mut state, hit);
    type_text(&mut state, "worker");
    assert_eq!(agent_hits(&mut state), ["pane_22", "pane_21"]);
    assert_eq!(
        state.agent_search.as_ref().unwrap().selected.as_deref(),
        Some("pane_22")
    );
    state.handle_input_bytes(b"\x1b[B");
    assert_eq!(
        state.agent_search.as_ref().unwrap().selected.as_deref(),
        Some("pane_21")
    );
    let outcome = state.handle_input_bytes(b"\r");
    assert_eq!(focused_pane(&outcome), Some("pane_21"));
    assert!(state.agent_search.is_none());
    assert_eq!(state.mode, ClientShellMode::Terminal);

    let hit = state.hits.agent_search;
    click(&mut state, hit);
    type_text(&mut state, "24");
    assert_eq!(agent_hits(&mut state), ["pane_24"]);
    for _ in 0..2 {
        state.handle_input_bytes(&[0x7f]);
    }
    type_text(&mut state, "SPACE-21");
    assert_eq!(agent_hits(&mut state), ["pane_21"]);
    type_text(&mut state, "zz");
    assert!(agent_hits(&mut state).is_empty());
    let frame = state.compose(100, 60).unwrap();
    assert!(frame_rows(&frame).join("\n").contains("no match"));

    state.handle_input_bytes(b"\x1b");
    assert!(state.agent_search.is_none());
    assert_eq!(agent_hits(&mut state).len(), 4);
}

#[test]
fn tree_search_keeps_dimmed_ancestors_and_selects_the_match() {
    let mut state = panel_state(wave_snapshot(), AgentPanelMode::Tree);
    state.agent_tree_collapsed.insert("pane_12".into());
    let hit = state.hits.agent_search;
    click(&mut state, hit);
    type_text(&mut state, "sub");
    assert_eq!(agent_hits(&mut state), ["pane_12", "pane_21", "pane_24"]);
    let view = state.agent_panel_view();
    let snapshot = state.snapshot.as_deref().unwrap();
    let entries = view.entries(snapshot, state.config.agent_panel_sort);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.shape.dimmed)
            .collect::<Vec<_>>(),
        [true, true, false]
    );
    assert_eq!(
        state.agent_search.as_ref().unwrap().selected.as_deref(),
        Some("pane_24")
    );
}

#[test]
fn agent_panel_entries_are_cached_until_an_input_changes() {
    let mut state = panel_state(wave_snapshot(), AgentPanelMode::List);
    let built = state.agent_panel_cache.computations;
    state.compose(100, 60).unwrap();
    state.compose(100, 60).unwrap();
    assert_eq!(state.agent_panel_cache.computations, built);

    let hit = state.hits.agent_mode_toggle;
    click(&mut state, hit);
    state.compose(100, 60).unwrap();
    state.compose(100, 60).unwrap();
    assert_eq!(state.agent_panel_cache.computations, built + 1);

    state.agent_tree_collapsed.insert("pane_12".into());
    state.compose(100, 60).unwrap();
    assert_eq!(state.agent_panel_cache.computations, built + 2);

    let mut next = state.snapshot.as_deref().unwrap().clone();
    next.revision += 1;
    state.set_snapshot(Box::new(next));
    state.refresh_agent_panel();
    state.refresh_agent_panel();
    assert_eq!(state.agent_panel_cache.computations, built + 3);
}

// Multi-machine agents panel: the same toggle, tree and search per machine.

fn build_profile() -> crate::client::endpoint::SavedSshEndpoint {
    crate::client::endpoint::SavedSshEndpoint {
        id: crate::client::endpoint::ProfileId::parse("0123456789abcdef0123456789abcdef").unwrap(),
        label: "Build".into(),
        target: "dev@build.example".into(),
        session: "agents".into(),
        enabled: true,
    }
}

/// Remote wave: w12 -> w21 and w21 -> w22 -> w24 (a different tree than the
/// local one), agents named `r-*`, pane ids colliding with the local ones.
fn remote_wave_snapshot() -> ClientShellSnapshot {
    let mut projected = wave_snapshot();
    projected.boot_id = "remote-boot".into();
    projected.workspace_parents.clear();
    for (child, parent) in [("ws_21", "ws_12"), ("ws_22", "ws_21"), ("ws_24", "ws_22")] {
        projected
            .workspace_parents
            .insert(child.into(), parent.into());
    }
    for agent in &mut projected.agents {
        agent.name = agent.name.as_ref().map(|name| format!("r-{name}"));
    }
    projected
}

fn machines_state(mode: AgentPanelMode) -> (ClientShellState, ClientEndpointId) {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.agent_panel_mode = mode;
    let profile = build_profile();
    let remote = ClientEndpointId::Ssh(profile.id.clone());
    state.set_endpoint_catalog(&[profile]);
    state.set_endpoint_status(&remote, ClientEndpointStatus::Online);
    state.set_snapshot(Box::new(wave_snapshot()));
    state.set_pane_surface(surface());
    state.set_endpoint_snapshot(&remote, Box::new(remote_wave_snapshot()));
    assert!(state.multi_endpoint_active());
    state.compose(100, 60).unwrap();
    (state, remote)
}

fn endpoint_agent_hits(state: &mut ClientShellState) -> Vec<(ClientEndpointId, String)> {
    state.compose(100, 60).unwrap();
    state
        .hits
        .endpoint_agents
        .iter()
        .map(|(_, endpoint_id, pane_id)| (endpoint_id.clone(), pane_id.clone()))
        .collect()
}

fn qualified(endpoint_id: &ClientEndpointId, panes: &[&str]) -> Vec<(ClientEndpointId, String)> {
    panes
        .iter()
        .map(|pane_id| (endpoint_id.clone(), (*pane_id).to_owned()))
        .collect()
}

#[test]
fn machines_panel_tree_follows_each_machines_own_space_tree() {
    let (mut state, remote) = machines_state(AgentPanelMode::Tree);
    let frame = state.compose(100, 60).unwrap();
    let text = frame_rows(&frame).join("\n");
    assert!(text.contains("├─"), "{text}");
    assert!(text.contains("└─"), "{text}");
    assert!(!text.contains('…'), "{text}");
    let mut expected = qualified(
        &ClientEndpointId::Local,
        &["pane_12", "pane_21", "pane_24", "pane_22"],
    );
    expected.extend(qualified(
        &remote,
        &["pane_12", "pane_21", "pane_22", "pane_24"],
    ));
    assert_eq!(endpoint_agent_hits(&mut state), expected);
    // One toggle per parent row, two parents locally and three remotely.
    assert_eq!(state.hits.endpoint_agent_tree_toggles.len(), 5);
}

#[test]
fn machines_panel_header_toggle_and_search_field_are_drawn() {
    let (mut state, _) = machines_state(AgentPanelMode::List);
    let frame = state.compose(100, 60).unwrap();
    let text = frame_rows(&frame).join("\n");
    assert!(text.contains("▾ list"), "{text}");
    assert!(text.contains("search agents"), "{text}");
    assert!(!text.contains('…'), "{text}");
    let toggle = state.hits.agent_mode_toggle;
    click(&mut state, toggle);
    assert_eq!(state.agent_panel_mode, AgentPanelMode::Tree);
    let frame = state.compose(100, 60).unwrap();
    assert!(frame_rows(&frame).join("\n").contains("▾ tree"));
    assert_eq!(endpoint_agent_hits(&mut state).len(), 8);
}

#[test]
fn machines_panel_tree_toggle_collapses_only_that_machines_row() {
    let (mut state, remote) = machines_state(AgentPanelMode::Tree);
    let toggle = state
        .hits
        .endpoint_agent_tree_toggles
        .iter()
        .find(|(_, endpoint_id, pane_id)| endpoint_id == &remote && pane_id == "pane_12")
        .map(|(rect, _, _)| *rect)
        .expect("remote parent toggle");
    let outcome = click(&mut state, toggle);
    assert!(
        outcome.actions.is_empty(),
        "toggle does not focus the agent"
    );
    let mut expected = qualified(
        &ClientEndpointId::Local,
        &["pane_12", "pane_21", "pane_24", "pane_22"],
    );
    expected.extend(qualified(&remote, &["pane_12"]));
    assert_eq!(endpoint_agent_hits(&mut state), expected);
    let toggle = state
        .hits
        .endpoint_agent_tree_toggles
        .iter()
        .find(|(_, endpoint_id, _)| endpoint_id == &remote)
        .map(|(rect, _, _)| *rect)
        .unwrap();
    click(&mut state, toggle);
    assert_eq!(endpoint_agent_hits(&mut state).len(), 8);
}

#[test]
fn machines_panel_search_filters_across_machines_and_enter_focuses_remote() {
    let (mut state, remote) = machines_state(AgentPanelMode::List);
    let hit = state.hits.agent_search;
    click(&mut state, hit);
    assert_eq!(state.mode, ClientShellMode::Navigate);
    assert!(state.agent_search.is_some());
    type_text(&mut state, "worker");
    let hits = endpoint_agent_hits(&mut state);
    assert_eq!(hits.len(), 4, "{hits:?}");
    assert!(hits
        .iter()
        .all(|(_, pane_id)| pane_id == "pane_21" || pane_id == "pane_22"));
    for _ in 0.."worker".len() {
        state.handle_input_bytes(&[0x7f]);
    }
    type_text(&mut state, "r-worker-a");
    assert_eq!(
        endpoint_agent_hits(&mut state),
        qualified(&remote, &["pane_21"])
    );
    let outcome = state.handle_input_bytes(b"\r");
    assert!(
        outcome.actions.iter().any(|action| matches!(
            action,
            ClientShellAction::ActivateEndpoint {
                endpoint_id,
                target: Some(ClientEndpointFocusTarget::Pane(pane_id)),
            } if endpoint_id == &remote && pane_id == "pane_21"
        )),
        "{:?}",
        outcome.actions
    );
    assert!(state.agent_search.is_none());
    assert_ne!(state.mode, ClientShellMode::Navigate);
}

#[test]
fn machines_panel_tree_search_keeps_dimmed_ancestors_per_machine() {
    let (mut state, remote) = machines_state(AgentPanelMode::Tree);
    let hit = state.hits.agent_search;
    click(&mut state, hit);
    type_text(&mut state, "r-sub");
    assert_eq!(
        endpoint_agent_hits(&mut state),
        qualified(&remote, &["pane_12", "pane_21", "pane_22", "pane_24"])
    );
    let search = state.agent_search.as_ref().unwrap();
    assert_eq!(search.selected.as_deref(), Some("pane_24"));
    assert_eq!(search.selected_endpoint.as_ref(), Some(&remote));
    type_text(&mut state, "zz");
    assert!(endpoint_agent_hits(&mut state).is_empty());
    let frame = state.compose(100, 60).unwrap();
    assert!(frame_rows(&frame).join("\n").contains("no match"));
}

#[test]
fn machines_panel_hides_a_connecting_session() {
    let (mut state, _) = machines_state(AgentPanelMode::Tree);
    let target = ClientEndpointId::LocalSession("donny".into());
    state.add_local_session_endpoint(target.clone());
    let mut donny = wave_snapshot();
    donny.boot_id = "donny-boot".into();
    for agent in &mut donny.agents {
        agent.name = Some("donny-agent".into());
    }
    state.cache_endpoint_snapshot_inactive_for_generation(&target, 2, Box::new(donny));
    state.set_endpoint_status(&target, ClientEndpointStatus::Online);
    assert!(endpoint_agent_hits(&mut state)
        .iter()
        .all(|(endpoint_id, _)| endpoint_id != &target));
    let hit = state.hits.agent_search;
    click(&mut state, hit);
    type_text(&mut state, "donny");
    assert!(endpoint_agent_hits(&mut state).is_empty());
    assert!(state.agent_search.as_ref().unwrap().selected.is_none());
}

#[test]
fn machines_panel_entries_are_cached_until_an_input_changes() {
    let (mut state, remote) = machines_state(AgentPanelMode::Tree);
    let built = state.agent_panel_cache.computations;
    let uncached = super::space_layout::uncached_builds();
    state.compose(100, 60).unwrap();
    state.compose(100, 60).unwrap();
    assert_eq!(state.agent_panel_cache.computations, built);
    assert_eq!(super::space_layout::uncached_builds(), uncached);

    let toggle = state
        .hits
        .endpoint_agent_tree_toggles
        .iter()
        .find(|(_, endpoint_id, _)| endpoint_id == &remote)
        .map(|(rect, _, _)| *rect)
        .unwrap();
    click(&mut state, toggle);
    state.compose(100, 60).unwrap();
    state.compose(100, 60).unwrap();
    assert_eq!(
        state.agent_panel_cache.computations,
        built + 1,
        "only the remote machine rebuilds"
    );
    assert_eq!(super::space_layout::uncached_builds(), uncached);
}
