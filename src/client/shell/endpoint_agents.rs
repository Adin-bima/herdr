use super::render::put_text;
use super::*;

pub(super) fn render_collapsed(
    buffer: &mut Buffer,
    area: Rect,
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    let rows = agent_rows(endpoints, active_endpoint_id, config);
    for (index, row) in rows.into_iter().take(area.height as usize).enumerate() {
        let rect = Rect::new(area.x, area.y + index as u16, area.width, 1);
        if row.agent.focused {
            buffer.set_style(rect, Style::default().bg(config.palette.active_row_bg));
        }
        let initial = row.machine_label.chars().next().unwrap_or('?');
        put_text(
            buffer,
            rect.x,
            rect.y,
            rect.width,
            &format!(
                "{initial}{}",
                status_icon(row.agent.status, config.status_indicators)
            ),
            Style::default()
                .fg(if row.stale {
                    config.palette.overlay0
                } else {
                    status_color(row.agent.status, &config.palette)
                })
                .add_modifier(if row.stale {
                    Modifier::DIM
                } else {
                    Modifier::empty()
                }),
        );
        hits.endpoint_agents
            .push((rect, row.endpoint_id, row.agent.pane_id));
    }
}

pub(super) fn render_expanded(
    buffer: &mut Buffer,
    area: Rect,
    agent_view_label: Option<&str>,
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
    panel: &super::agent_tree::AgentPanelView<'_>,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
) {
    if !super::agent_sidebar::render_agent_panel_chrome(
        buffer,
        area,
        agent_view_label,
        panel,
        config,
        hits,
    ) {
        return;
    }
    let lines = machine_agent_lines(
        endpoints,
        active_endpoint_id,
        agent_view_label,
        config,
        panel,
    );
    let selected = panel.search.and_then(|search| {
        Some((
            search.selected_endpoint.as_ref()?,
            search.selected.as_deref()?,
        ))
    });
    let empty_message = if panel.filter().is_some() {
        Some(" no match")
    } else {
        agent_view_label.map(|_| " no matching agents")
    };
    super::agent_sidebar::render_agent_list(
        buffer,
        area,
        &lines,
        empty_message,
        config,
        agent_scroll,
        hits,
        MachineAgentLine::height,
        |buffer, rect, line, hits| {
            let row = match line {
                MachineAgentLine::Machine { label, stale } => {
                    render_machine_line(buffer, rect, label, *stale, config);
                    return;
                }
                MachineAgentLine::Agent(row) => row,
            };
            match &row.shape {
                Some(shape) => {
                    if let Some(toggle) = super::agent_sidebar::render_agent_tree_row(
                        buffer, rect, shape, &row.agent, config,
                    ) {
                        hits.endpoint_agent_tree_toggles.push((
                            toggle,
                            row.endpoint_id.clone(),
                            row.agent.pane_id.clone(),
                        ));
                    }
                }
                None => super::agent_sidebar::render_agent_row(buffer, rect, &row.agent, config),
            }
            super::agent_sidebar::style_agent_panel_row(
                buffer,
                rect,
                selected == Some((&row.endpoint_id, row.agent.pane_id.as_str())),
                row.stale || row.shape.is_some_and(|shape| shape.dimmed),
                config,
            );
            hits.endpoint_agents
                .push((rect, row.endpoint_id.clone(), row.agent.pane_id.clone()));
        },
    );
}

/// Tree mode heading naming the machine whose agents follow.
fn render_machine_line(
    buffer: &mut Buffer,
    rect: Rect,
    label: &str,
    stale: bool,
    config: &ClientShellConfig,
) {
    put_text(
        buffer,
        rect.x,
        rect.y,
        rect.width,
        &format!(" {label}"),
        Style::default()
            .fg(config.palette.overlay0)
            .add_modifier(if stale {
                Modifier::BOLD | Modifier::DIM
            } else {
                Modifier::BOLD
            }),
    );
}

impl ClientShellState {
    /// Lines of the multi-machine agents panel as this frame draws them.
    fn machine_agent_panel_lines(&self) -> Vec<MachineAgentLine> {
        machine_agent_lines(
            self.presented_endpoints(),
            &self.active_endpoint_id,
            self.snapshot
                .as_deref()
                .and_then(|snapshot| snapshot.agent_view_label.as_deref()),
            &self.config,
            &self.agent_panel_view(),
        )
    }

    /// Multi-machine rows agent search can select: shown matches, not the
    /// dimmed ancestors kept for their path.
    pub(super) fn machine_agent_search_targets(&self) -> Vec<(ClientEndpointId, String)> {
        self.machine_agent_panel_lines()
            .into_iter()
            .filter_map(|line| match line {
                MachineAgentLine::Agent(row) if !row.shape.is_some_and(|shape| shape.dimmed) => {
                    Some((row.endpoint_id, row.agent.pane_id))
                }
                _ => None,
            })
            .collect()
    }

    pub(super) fn reveal_endpoint_agent(
        &mut self,
        endpoint_id: &ClientEndpointId,
        pane_id: &str,
        body_height: u16,
    ) {
        if body_height == 0 {
            return;
        }
        let lines = self.machine_agent_panel_lines();
        let Some(target) = lines.iter().position(|line| {
            matches!(line, MachineAgentLine::Agent(row)
                if &row.endpoint_id == endpoint_id && row.agent.pane_id == pane_id)
        }) else {
            return;
        };
        let heights = lines
            .iter()
            .map(|line| line.height().max(1).min(u16::MAX as usize) as u16)
            .collect::<Vec<_>>();
        let mut gaps = vec![self.config.agents.row_gap; lines.len()];
        if let Some(last) = gaps.last_mut() {
            *last = 0;
        }
        self.agent_scroll = super::scroll::list_scroll_start_to_reveal(
            &heights,
            &gaps,
            body_height,
            self.agent_scroll,
            target,
        );
    }
}

/// One drawn line of the multi-machine agents panel.
enum MachineAgentLine {
    /// Tree mode: the machine whose agent tree follows.
    Machine {
        label: String,
        stale: bool,
    },
    Agent(EndpointAgentRow),
}

impl MachineAgentLine {
    fn height(&self) -> usize {
        match self {
            Self::Machine { .. } => 1,
            Self::Agent(row) => row.agent.rows.len(),
        }
    }
}

/// Multi-machine agents panel lines. List mode keeps the cross-machine order
/// and only filters; Tree mode draws one section per machine, each following
/// that machine's own space tree.
fn machine_agent_lines(
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    agent_view_label: Option<&str>,
    config: &ClientShellConfig,
    panel: &super::agent_tree::AgentPanelView<'_>,
) -> Vec<MachineAgentLine> {
    let mode = panel.machines_mode(agent_view_label);
    let sections = endpoints
        .iter()
        .filter_map(|endpoint| {
            let snapshot = endpoint.snapshot.as_deref()?;
            Some((
                endpoint,
                snapshot,
                panel.machine_entries(&endpoint.endpoint_id, snapshot, mode),
            ))
        })
        .collect::<Vec<_>>();
    if mode == super::agent_tree::AgentPanelMode::List {
        let mut rows = agent_rows(endpoints, active_endpoint_id, config);
        if panel.filter().is_some() {
            let matching = sections
                .iter()
                .flat_map(|(endpoint, _, entries)| {
                    entries
                        .iter()
                        .map(|entry| (&endpoint.endpoint_id, entry.pane_id.as_str()))
                })
                .collect::<HashSet<_>>();
            rows.retain(|row| matching.contains(&(&row.endpoint_id, row.agent.pane_id.as_str())));
        }
        return rows.into_iter().map(MachineAgentLine::Agent).collect();
    }
    let mut lines = Vec::new();
    for (endpoint, snapshot, entries) in &sections {
        if entries.is_empty() {
            continue;
        }
        lines.push(MachineAgentLine::Machine {
            label: endpoint.label.clone(),
            stale: endpoint.status != ClientEndpointStatus::Online,
        });
        lines.extend(entries.iter().filter_map(|entry| {
            // The section heading names the machine, so rows leave it out
            // and keep their width for the tree guides.
            let mut agent =
                super::agent_sidebar::agent_row(snapshot, &entry.pane_id, config, None)?;
            agent.status = entry.status;
            agent.focused &= &endpoint.endpoint_id == active_endpoint_id;
            Some(MachineAgentLine::Agent(EndpointAgentRow {
                endpoint_id: endpoint.endpoint_id.clone(),
                machine_label: endpoint.label.clone(),
                stale: endpoint.status != ClientEndpointStatus::Online,
                agent,
                shape: Some(entry.shape),
            }))
        }));
    }
    lines
}

struct EndpointAgentRow {
    endpoint_id: ClientEndpointId,
    machine_label: String,
    stale: bool,
    agent: super::agent_sidebar::AgentRow,
    /// Tree shape in Tree mode; `None` in List mode.
    shape: Option<WorkspaceEntry>,
}

fn agent_rows(
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
) -> Vec<EndpointAgentRow> {
    let mut rendered_rows = endpoints
        .iter()
        .filter_map(|endpoint| {
            endpoint.snapshot.as_deref().map(|snapshot| {
                snapshot
                    .agents
                    .iter()
                    .filter_map(|agent| {
                        super::agent_sidebar::agent_row(
                            snapshot,
                            &agent.pane_id,
                            config,
                            Some(&endpoint.label),
                        )
                    })
                    .map(|agent| ((endpoint.endpoint_id.clone(), agent.pane_id.clone()), agent))
                    .collect::<Vec<_>>()
            })
        })
        .flatten()
        .collect::<HashMap<_, _>>();

    super::aggregate_navigation::aggregate_agent_rows(
        endpoints,
        active_endpoint_id,
        config.agent_panel_sort,
    )
    .into_iter()
    .filter_map(|row| {
        let key = (row.endpoint.endpoint_id.clone(), row.agent.pane_id.clone());
        let mut agent = rendered_rows.remove(&key)?;
        agent.focused &= row.endpoint.endpoint_id == active_endpoint_id;
        Some(EndpointAgentRow {
            endpoint_id: row.endpoint.endpoint_id.clone(),
            machine_label: row.endpoint.label.to_owned(),
            stale: row.endpoint.stale(),
            agent,
            shape: None,
        })
    })
    .collect()
}
