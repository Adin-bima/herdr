use std::collections::HashMap;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Paragraph, Widget},
};

use super::*;

pub(super) struct AgentRow {
    pub(super) pane_id: String,
    pub(super) status: crate::api::schema::AgentStatus,
    pub(super) focused: bool,
    pub(super) rows: Vec<Vec<crate::ui::ResolvedToken>>,
}

pub(super) fn ordered_agent_pane_ids(
    snapshot: &ClientShellSnapshot,
    sort: crate::config::AgentPanelSortConfig,
) -> Vec<String> {
    if snapshot.agent_view_label.is_some() {
        return snapshot
            .agent_order
            .iter()
            .filter(|pane_id| {
                snapshot
                    .agents
                    .iter()
                    .any(|agent| agent.pane_id == pane_id.as_str())
            })
            .cloned()
            .collect();
    }
    let mut agents = snapshot.agents.iter().collect::<Vec<_>>();
    if sort == crate::config::AgentPanelSortConfig::Priority {
        agents.sort_by_key(|agent| {
            (
                std::cmp::Reverse(status_priority(agent.agent_status)),
                std::cmp::Reverse(agent.state_change_seq),
            )
        });
    }
    agents
        .into_iter()
        .map(|agent| agent.pane_id.clone())
        .collect()
}

pub(super) fn render_agent_panel(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    panel: &super::agent_tree::AgentPanelView<'_>,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
) {
    if !render_agent_panel_chrome(
        buffer,
        area,
        snapshot.agent_view_label.as_deref(),
        panel,
        config,
        hits,
    ) {
        return;
    }

    let tree = panel.effective_mode(snapshot) == super::agent_tree::AgentPanelMode::Tree;
    let filtering = panel.filter().is_some();
    let selected = panel.search.and_then(|search| search.selected.as_deref());
    let entries = panel.entries(snapshot, config.agent_panel_sort);
    let rows = entries
        .iter()
        .filter_map(|entry| {
            let mut row = agent_row(snapshot, &entry.pane_id, config, None)?;
            row.status = entry.status;
            Some((entry, row))
        })
        .collect::<Vec<_>>();
    let empty_message = if filtering {
        Some(" no match")
    } else {
        snapshot
            .agent_view_label
            .as_ref()
            .map(|_| " no matching agents")
    };
    render_agent_list(
        buffer,
        area,
        &rows,
        empty_message,
        config,
        agent_scroll,
        hits,
        |(_, row)| row.rows.len(),
        |buffer, rect, (entry, row), hits| {
            hits.agents.push((rect, row.pane_id.clone()));
            if tree {
                if let Some(toggle) = render_agent_tree_row(buffer, rect, &entry.shape, row, config)
                {
                    hits.agent_tree_toggles
                        .push((toggle, entry.pane_id.clone()));
                }
            } else {
                render_agent_row(buffer, rect, row, config);
            }
            style_agent_panel_row(
                buffer,
                rect,
                selected == Some(row.pane_id.as_str()),
                entry.shape.dimmed,
                config,
            );
        },
    );
}

/// Agents panel header, its List/Tree toggle and the search field row.
/// Returns false when the panel has no room below the header line.
pub(super) fn render_agent_panel_chrome(
    buffer: &mut Buffer,
    area: Rect,
    agent_view_label: Option<&str>,
    panel: &super::agent_tree::AgentPanelView<'_>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> bool {
    if !render_agent_panel_header(buffer, area, agent_view_label, config, hits) {
        return false;
    }
    if agent_view_label.is_none() {
        render_agent_mode_toggle(buffer, area, panel.mode, config, hits);
    }
    render_agent_search_row(buffer, area, panel.search, config, hits);
    true
}

/// Highlights the search selection and dims a search row kept only as the
/// ancestor of a match.
pub(super) fn style_agent_panel_row(
    buffer: &mut Buffer,
    rect: Rect,
    selected: bool,
    dimmed: bool,
    config: &ClientShellConfig,
) {
    if selected {
        buffer.set_style(rect, Style::default().bg(config.palette.selection_bg));
    }
    if dimmed {
        buffer.set_style(
            rect,
            Style::default()
                .fg(config.palette.overlay0)
                .add_modifier(Modifier::DIM),
        );
    }
}

/// `▾ list` / `▾ tree` toggle in the agents header, left of the sort label,
/// drawn only when it fits without touching the title or the sort label.
fn render_agent_mode_toggle(
    buffer: &mut Buffer,
    area: Rect,
    mode: super::agent_tree::AgentPanelMode,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    hits.agent_mode_toggle = Rect::default();
    let y = area.y + 1;
    let free_from = area.x.saturating_add(display_width(" agents") as u16 + 1);
    let free_to = if hits.agent_sort_toggle.width > 0 {
        hits.agent_sort_toggle.x.saturating_sub(1)
    } else {
        let sort_label = match config.agent_panel_sort {
            crate::config::AgentPanelSortConfig::Spaces => "grouped",
            crate::config::AgentPanelSortConfig::Priority => "priority",
        };
        area.right()
            .saturating_sub(display_width(sort_label) as u16)
            .saturating_sub(1)
    };
    let label = mode.label();
    let width = 2 + display_width(label) as u16;
    if free_to.saturating_sub(free_from) < width {
        return;
    }
    let rect = Rect::new(free_to - width, y, width, 1);
    put_text(
        buffer,
        rect.x,
        y,
        2,
        "▾ ",
        Style::default().fg(config.palette.accent),
    );
    put_text(
        buffer,
        rect.x + 2,
        y,
        rect.width - 2,
        label,
        Style::default().fg(config.palette.overlay0),
    );
    if config.mouse_capture {
        hits.agent_mode_toggle = rect;
    }
}

/// Always-visible search field on the row under the agents header; clicking
/// it opens agent search, even from a pane.
fn render_agent_search_row(
    buffer: &mut Buffer,
    area: Rect,
    search: Option<&super::agent_tree::AgentSearch>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    hits.agent_search = Rect::default();
    if area.height < 3 || area.width < 3 {
        return;
    }
    let palette = &config.palette;
    let y = area.y + 2;
    if config.mouse_capture {
        hits.agent_search = Rect::new(area.x, y, area.width, 1);
    }
    put_text(
        buffer,
        area.x,
        y,
        2,
        " /",
        Style::default().fg(if search.is_some() {
            palette.accent
        } else {
            palette.overlay0
        }),
    );
    let field = Rect::new(area.x + 3, y, area.width.saturating_sub(4), 1);
    let Some(search) = search else {
        put_text(
            buffer,
            field.x,
            y,
            field.width,
            "search agents",
            Style::default().fg(palette.overlay0),
        );
        return;
    };
    let (text, cursor) = search.query.viewport(field.width);
    put_text(
        buffer,
        field.x,
        y,
        field.width,
        text,
        Style::default().fg(palette.text),
    );
    if cursor < field.width {
        if let Some(cell) = buffer.cell_mut((field.x + cursor, y)) {
            cell.set_style(Style::default().add_modifier(Modifier::REVERSED));
        }
    }
}

/// Tree mode row: guides before the tokens and, on a parent row, a
/// collapse toggle at the right edge. Returns the toggle's click target.
pub(super) fn render_agent_tree_row(
    buffer: &mut Buffer,
    rect: Rect,
    shape: &WorkspaceEntry,
    row: &AgentRow,
    config: &ClientShellConfig,
) -> Option<Rect> {
    let max_depth = super::space_layout::max_drawn_depth(rect.width as usize, 2);
    let shape = super::space_list::with_drawn_depth(shape, max_depth);
    let prefix = |row_index: usize| {
        if shape.indented {
            super::space_list::tree_prefix(&shape, row_index)
        } else if row_index == 0 {
            " ".to_owned()
        } else {
            "   ".to_owned()
        }
    };
    let right_margin = if shape.tree_toggle.is_some() { 2 } else { 0 };
    render_agent_row_lines(buffer, rect, row, config, &prefix, right_margin);
    let collapsed = shape.tree_toggle?;
    let toggle = Rect::new(rect.right().saturating_sub(1), rect.y, 1, 1);
    put_text(
        buffer,
        toggle.x,
        toggle.y,
        toggle.width,
        if collapsed { "▸" } else { "▾" },
        Style::default().fg(config.palette.accent),
    );
    config.mouse_capture.then_some(toggle)
}

pub(super) fn render_agent_panel_header(
    buffer: &mut Buffer,
    area: Rect,
    agent_view_label: Option<&str>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> bool {
    if area.height == 0 {
        return false;
    }
    put_text(
        buffer,
        area.x,
        area.y,
        area.width,
        &"─".repeat(area.width as usize),
        Style::default().fg(config.palette.surface_dim),
    );
    if area.height < 2 {
        return false;
    }
    put_text(
        buffer,
        area.x,
        area.y + 1,
        area.width,
        " agents",
        Style::default()
            .fg(config.palette.overlay0)
            .add_modifier(Modifier::BOLD),
    );
    let sort_label = agent_view_label.unwrap_or(match config.agent_panel_sort {
        crate::config::AgentPanelSortConfig::Spaces => "grouped",
        crate::config::AgentPanelSortConfig::Priority => "priority",
    });
    let sort_width = display_width(sort_label).min(area.width as usize) as u16;
    let sort_rect = Rect::new(
        area.right().saturating_sub(sort_width),
        area.y + 1,
        sort_width,
        1,
    );
    hits.agent_sort_toggle = if config.mouse_capture && agent_view_label.is_none() {
        sort_rect
    } else {
        Rect::default()
    };
    put_text(
        buffer,
        sort_rect.x,
        sort_rect.y,
        sort_rect.width,
        sort_label,
        Style::default()
            .fg(if agent_view_label.is_some() {
                config.palette.accent
            } else {
                config.palette.overlay0
            })
            .add_modifier(Modifier::BOLD),
    );
    true
}

pub(super) fn render_agent_list<T>(
    buffer: &mut Buffer,
    area: Rect,
    rows: &[T],
    empty_message: Option<&str>,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
    row_lines: impl Fn(&T) -> usize,
    mut render_row: impl FnMut(&mut Buffer, Rect, &T, &mut ShellHitMap),
) {
    let body = Rect::new(
        area.x,
        area.y.saturating_add(3),
        area.width,
        area.height.saturating_sub(3),
    );
    hits.agent_body = body;
    if body.is_empty() || rows.is_empty() {
        *agent_scroll = 0;
        if let Some(message) = empty_message.filter(|_| !body.is_empty()) {
            put_text(
                buffer,
                body.x,
                body.y,
                body.width,
                message,
                Style::default()
                    .fg(config.palette.overlay0)
                    .add_modifier(Modifier::DIM),
            );
        }
        return;
    }

    let row_heights = rows
        .iter()
        .map(|row| row_lines(row).max(1).min(u16::MAX as usize) as u16)
        .collect::<Vec<_>>();
    let gaps = rows
        .iter()
        .enumerate()
        .map(|(index, _)| {
            if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            }
        })
        .collect::<Vec<_>>();
    let metrics =
        super::scroll::list_scroll_metrics(&row_heights, &gaps, body.height, *agent_scroll);
    hits.agent_max_scroll = metrics.max_offset_from_bottom;
    hits.agent_scroll_metrics = Some(metrics);
    *agent_scroll = metrics
        .max_offset_from_bottom
        .saturating_sub(metrics.offset_from_bottom);
    let show_scrollbar = metrics.max_offset_from_bottom > 0 && body.width > 1;
    let content_width = body.width.saturating_sub(u16::from(show_scrollbar));
    let mut y = body.y;
    for (index, row) in rows.iter().enumerate().skip(*agent_scroll) {
        let height = row_heights[index].min(body.height);
        if y.saturating_add(height) > body.bottom() {
            break;
        }
        let rect = Rect::new(body.x, y, content_width, height);
        render_row(buffer, rect, row, hits);
        y = y
            .saturating_add(height)
            .saturating_add(if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            });
    }

    if show_scrollbar {
        let track = Rect::new(body.right().saturating_sub(1), body.y, 1, body.height);
        hits.agent_scrollbar = track;
        super::scroll::render_list_scrollbar(buffer, track, metrics, &config.palette);
    }
}

pub(super) fn agent_row(
    snapshot: &ClientShellSnapshot,
    pane_id: &str,
    config: &ClientShellConfig,
    machine: Option<&str>,
) -> Option<AgentRow> {
    let agent = snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == pane_id)?;
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == agent.workspace_id)?;
    let tab = snapshot.tabs.iter().find(|tab| tab.tab_id == agent.tab_id);
    let pane = snapshot
        .panes
        .iter()
        .find(|pane| pane.pane_id == agent.pane_id);
    let tab_count = snapshot
        .tabs
        .iter()
        .filter(|candidate| candidate.workspace_id == agent.workspace_id)
        .count();
    let tab_label = tab
        .filter(|tab| tab_count > 1 || tab.custom_label)
        .map(|tab| tab.label.as_str());
    let agent_label = agent
        .display_agent
        .as_deref()
        .or(agent.name.as_deref())
        .or(agent.agent.as_deref())
        .or(agent.title.as_deref());
    let labels = agent
        .state_labels
        .iter()
        .cloned()
        .collect::<HashMap<_, _>>();
    let tokens = agent.tokens.iter().cloned().collect::<HashMap<_, _>>();
    let state_text = labels
        .get(status_text(agent.agent_status))
        .map(String::as_str)
        .unwrap_or_else(|| sidebar_status_text(agent.agent_status));
    let canonical_agent = agent
        .agent
        .as_deref()
        .and_then(crate::detect::parse_agent_label);
    let rows = crate::ui::sidebar_agent_rows(
        &config.agents,
        crate::ui::AgentTokenContext {
            machine,
            workspace: &workspace.label,
            tab: tab_label,
            pane: agent
                .title
                .as_deref()
                .or_else(|| pane.and_then(|pane| pane.label.as_deref())),
            agent_label,
            terminal_title: agent.terminal_title.as_deref(),
            terminal_title_stripped: agent.terminal_title_stripped.as_deref(),
            canonical_agent,
            tokens: &tokens,
        },
        state_text,
    );
    Some(AgentRow {
        pane_id: agent.pane_id.clone(),
        status: agent.agent_status,
        focused: agent.focused,
        rows,
    })
}

pub(super) fn render_agent_row(
    buffer: &mut Buffer,
    rect: Rect,
    row: &AgentRow,
    config: &ClientShellConfig,
) {
    let prefix = |row_index: usize| " ".repeat(if row_index == 0 { 1 } else { 3 });
    render_agent_row_lines(buffer, rect, row, config, &prefix, 0);
}

/// Draws an agent's token rows, each after `prefix(row_index)` drawn in the
/// guide color, keeping `right_margin` columns free at the right edge.
fn render_agent_row_lines(
    buffer: &mut Buffer,
    rect: Rect,
    row: &AgentRow,
    config: &ClientShellConfig,
    prefix: &dyn Fn(usize) -> String,
    right_margin: u16,
) {
    let palette = &config.palette;
    let row_style = if row.focused {
        Style::default().bg(palette.active_row_bg)
    } else {
        Style::default()
    };
    let name_style = if row.focused {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(palette.subtext0)
            .add_modifier(Modifier::BOLD)
    };
    let status_style = Style::default().fg(status_color(row.status, palette));
    let secondary = Style::default().fg(palette.overlay0);
    let icon = (
        status_icon(row.status, config.status_indicators),
        Style::default().fg(status_color(row.status, palette)),
    );
    let rows = if row.rows.is_empty() {
        vec![vec![crate::ui::ResolvedToken {
            kind: crate::ui::ResolvedTokenKind::StateIcon,
            style: Default::default(),
        }]]
    } else {
        row.rows.clone()
    };
    for (index, tokens) in rows.iter().take(rect.height as usize).enumerate() {
        let prefix = prefix(index);
        let indent = display_width(&prefix);
        let mut spans = vec![if prefix.trim().is_empty() {
            ratatui::text::Span::raw(prefix)
        } else {
            ratatui::text::Span::styled(prefix, secondary)
        }];
        spans.extend(crate::ui::resolved_token_spans(
            tokens,
            icon,
            status_style,
            name_style,
            secondary,
            secondary,
            palette,
            (rect.width as usize)
                .saturating_sub(indent)
                .saturating_sub(right_margin as usize),
        ));
        Paragraph::new(Line::from(spans)).style(row_style).render(
            Rect::new(rect.x, rect.y + index as u16, rect.width, 1),
            buffer,
        );
    }
}

fn put_text(buffer: &mut Buffer, x: u16, y: u16, width: u16, text: &str, style: Style) {
    for (offset, character) in text.chars().take(width as usize).enumerate() {
        if let Some(cell) = buffer.cell_mut((x + offset as u16, y)) {
            cell.set_char(character).set_style(style);
        }
    }
}

fn display_width(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

fn sidebar_status_text(status: crate::api::schema::AgentStatus) -> &'static str {
    use crate::api::schema::AgentStatus;
    match status {
        AgentStatus::Blocked => "blocked",
        AgentStatus::Done => "done",
        AgentStatus::Working => "working",
        AgentStatus::Idle | AgentStatus::Unknown => "idle",
    }
}
