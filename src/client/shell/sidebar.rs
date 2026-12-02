use super::super::space_layout::{
    continuation_prefix, first_row_prefix_width, resolve_sections, SpaceBody, SpaceLayoutInputs,
    SpaceRow, SpaceSource,
};
use super::super::space_list::{tree_collapse_key, tree_prefix, SpaceListMode, SpaceListView};
use super::*;
use ratatui::{
    text::Line,
    widgets::{Paragraph, Widget},
};

fn workspace_selection_background(palette: &Palette) -> ratatui::style::Color {
    if palette.selection_bg == ratatui::style::Color::Reset {
        palette.active_row_bg
    } else {
        palette.selection_bg
    }
}

pub(in crate::client::shell) fn workspace_active_background(
    palette: &Palette,
    navigating: bool,
) -> ratatui::style::Color {
    // The fallback cursor shares the active-row color; only fill the cursor while navigating.
    if navigating && palette.selection_bg == ratatui::style::Color::Reset {
        palette.sidebar_bg
    } else {
        palette.active_row_bg
    }
}

/// Sections of the collapsed strip, top to bottom.
pub(in crate::client::shell) struct CollapsedSidebarSections {
    /// Top row holding the `⇄` session button.
    pub(in crate::client::shell) session: Rect,
    pub(in crate::client::shell) workspaces: Rect,
    pub(in crate::client::shell) divider_y: Option<u16>,
    pub(in crate::client::shell) detail: Rect,
}

pub(in crate::client::shell) fn collapsed_sidebar_sections(area: Rect) -> CollapsedSidebarSections {
    let content = Rect::new(area.x, area.y, area.width.saturating_sub(1), area.height);
    let mut sections = CollapsedSidebarSections {
        session: Rect::default(),
        workspaces: Rect::default(),
        divider_y: None,
        detail: Rect::default(),
    };
    if content.is_empty() {
        return sections;
    }
    let content = if content.height >= 2 {
        sections.session = Rect::new(content.x, content.y, content.width, 1);
        Rect::new(content.x, content.y + 1, content.width, content.height - 1)
    } else {
        content
    };
    if content.height < 7 {
        sections.workspaces = content;
        return sections;
    }
    let workspace_height = content.height.div_ceil(2);
    let divider_y = content.y + workspace_height;
    let detail_height = content.height.saturating_sub(workspace_height + 1);
    sections.workspaces = Rect::new(content.x, content.y, content.width, workspace_height);
    sections.divider_y = Some(divider_y);
    sections.detail = Rect::new(content.x, divider_y + 1, content.width, detail_height);
    sections
}

pub(crate) fn render_collapsed_sidebar(
    buffer: &mut Buffer,
    area: Rect,
    endpoint_id: &ClientEndpointId,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    selected_workspace_id: Option<&str>,
    session_menu_open: bool,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    let selection_background = workspace_selection_background(palette);
    let active_background = workspace_active_background(palette, selected_workspace_id.is_some());
    render_sidebar_background(buffer, area, palette);
    let CollapsedSidebarSections {
        session,
        workspaces: workspace_area,
        divider_y,
        detail: detail_area,
    } = collapsed_sidebar_sections(area);
    super::super::session_switcher::render_collapsed_session_button(
        buffer,
        session,
        area.right(),
        session_menu_open,
        config,
        hits,
    );
    for (index, workspace) in snapshot
        .workspaces
        .iter()
        .take(workspace_area.height as usize)
        .enumerate()
    {
        let rect = Rect::new(
            workspace_area.x,
            workspace_area.y + index as u16,
            workspace_area.width,
            1,
        );
        let selected = selected_workspace_id == Some(workspace.workspace_id.as_str());
        if selected {
            buffer.set_style(rect, Style::default().bg(selection_background));
        } else if workspace.focused {
            buffer.set_style(rect, Style::default().bg(active_background));
        }
        let number_style = if selected {
            Style::default()
                .fg(palette.overlay1)
                .bg(selection_background)
        } else if workspace.focused {
            Style::default().fg(palette.text).bg(active_background)
        } else {
            Style::default().fg(palette.overlay0)
        };
        put_text(
            buffer,
            rect.x,
            rect.y,
            rect.width.min(2),
            &format!("{:<2}", index + 1),
            number_style,
        );
        let status = workspace.agent_status;
        put_text(
            buffer,
            rect.x.saturating_add(2),
            rect.y,
            rect.width.saturating_sub(2),
            status_icon(status, config.status_indicators),
            Style::default().fg(status_color(status, palette)),
        );
        hits.workspaces.push(WorkspaceHit {
            rect,
            endpoint_id: endpoint_id.clone(),
            workspace_id: workspace.workspace_id.clone(),
            indented: false,
            group_toggle: None,
        });
    }

    if let Some(divider_y) = divider_y {
        put_text(
            buffer,
            workspace_area.x,
            divider_y,
            workspace_area.width,
            &"─".repeat(workspace_area.width as usize),
            Style::default().fg(palette.surface_dim),
        );
    }

    let detail_content = Rect::new(
        detail_area.x,
        detail_area.y,
        detail_area.width,
        detail_area.height.saturating_sub(1),
    );
    for (index, pane_id) in super::ordered_agent_pane_ids(snapshot, config.agent_panel_sort)
        .into_iter()
        .take(detail_content.height as usize)
        .enumerate()
    {
        let Some(agent) = snapshot
            .agents
            .iter()
            .find(|agent| agent.pane_id == pane_id)
        else {
            continue;
        };
        let rect = Rect::new(
            detail_content.x,
            detail_content.y + index as u16,
            detail_content.width,
            1,
        );
        if agent.focused {
            buffer.set_style(rect, Style::default().bg(palette.active_row_bg));
        }
        put_text(
            buffer,
            rect.x,
            rect.y,
            rect.width.min(2),
            &format!("{:<2}", index + 1),
            Style::default().fg(if agent.focused {
                palette.text
            } else {
                palette.overlay0
            }),
        );
        put_text(
            buffer,
            rect.x.saturating_add(2),
            rect.y,
            rect.width.saturating_sub(2),
            status_icon(agent.agent_status, config.status_indicators),
            Style::default().fg(status_color(agent.agent_status, palette)),
        );
        hits.agents.push((rect, pane_id));
    }
    hits.sidebar_toggle = if area.is_empty() || workspace_area.width == 0 {
        Rect::default()
    } else {
        Rect::new(
            workspace_area.x + workspace_area.width / 2,
            area.bottom().saturating_sub(1),
            1,
            1,
        )
    };
    put_text(
        buffer,
        hits.sidebar_toggle.x,
        hits.sidebar_toggle.y,
        hits.sidebar_toggle.width,
        "»",
        if super::super::global_menu::global_menu_attention(snapshot) {
            Style::default()
                .fg(palette.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette.overlay0)
        },
    );
}

/// Header row of the space list: `title` on the left, then (when they fit
/// without touching the title or each other) the `▾ list` / `▾ tree` toggle
/// at the right edge. The search field lives on the row below.
pub(in crate::client::shell) fn render_space_header(
    buffer: &mut Buffer,
    workspace_area: Rect,
    title: &str,
    mode: super::space_list::SpaceListMode,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    hits.space_mode_toggle = Rect::default();
    hits.space_search = Rect::default();
    put_text(
        buffer,
        workspace_area.x,
        workspace_area.y,
        workspace_area.width,
        title,
        Style::default()
            .fg(palette.overlay0)
            .add_modifier(Modifier::BOLD),
    );
    // First column the pieces after the title may use, one cell clear of it.
    let free_from = workspace_area
        .x
        .saturating_add(display_width(title))
        .saturating_add(1);
    let free_to = workspace_area.right().saturating_sub(1);

    let label = mode.label();
    let toggle_width = 2 + display_width(label);
    if free_to.saturating_sub(free_from) >= toggle_width {
        let rect = Rect::new(free_to - toggle_width, workspace_area.y, toggle_width, 1);
        put_text(
            buffer,
            rect.x,
            rect.y,
            2,
            "▾ ",
            Style::default().fg(palette.accent),
        );
        put_text(
            buffer,
            rect.x + 2,
            rect.y,
            rect.width - 2,
            label,
            Style::default().fg(palette.overlay0),
        );
        if config.mouse_capture {
            hits.space_mode_toggle = rect;
        }
    }
}

/// Search row under the session switcher: a `search spaces` placeholder, or
/// `/ text` with the cursor cell highlighted while search is open.
pub(in crate::client::shell) fn render_space_search_row(
    buffer: &mut Buffer,
    workspace_area: Rect,
    search: Option<&super::space_search::SpaceSearch>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    if workspace_area.height < WORKSPACE_HEADER_ROWS || workspace_area.width < 3 {
        return;
    }
    let y = workspace_area.y + 2;
    // The field is always visible; clicking it opens search, even from a pane.
    if config.mouse_capture {
        hits.space_search = Rect::new(workspace_area.x, y, workspace_area.width, 1);
    }
    put_text(
        buffer,
        workspace_area.x,
        y,
        2,
        " /",
        Style::default().fg(if search.is_some() {
            palette.accent
        } else {
            palette.overlay0
        }),
    );
    let field = Rect::new(
        workspace_area.x + 3,
        y,
        workspace_area.width.saturating_sub(4),
        1,
    );
    let Some(search) = search else {
        put_text(
            buffer,
            field.x,
            y,
            field.width,
            "search spaces",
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
        buffer[(field.x + cursor, y)].set_style(Style::default().add_modifier(Modifier::REVERSED));
    }
}

pub(in crate::client::shell) fn render_no_match(
    buffer: &mut Buffer,
    body: Rect,
    y: u16,
    palette: &Palette,
) {
    if y < body.bottom() {
        put_text(
            buffer,
            body.x,
            y,
            body.width,
            " no match",
            Style::default().fg(palette.overlay0),
        );
    }
}

pub(crate) fn render_sidebar(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    state: &mut ShellRenderState<'_>,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    render_sidebar_background(buffer, area, palette);
    hits.sidebar_divider = if area.is_empty() {
        Rect::default()
    } else {
        Rect::new(area.right().saturating_sub(1), area.y, 1, area.height)
    };
    let (workspace_area, detail_area) =
        crate::ui::expanded_sidebar_sections(area, state.sidebar_section_split);
    hits.sidebar_section_divider =
        crate::ui::sidebar_section_divider_rect(area, state.sidebar_section_split);
    render_space_header(
        buffer,
        workspace_area,
        " spaces",
        state.space_list_mode,
        config,
        hits,
    );
    super::super::session_switcher::render_session_row(
        buffer,
        workspace_area,
        state.session_label,
        state.session_menu_open,
        config,
        hits,
    );
    render_space_search_row(buffer, workspace_area, state.space_search, config, hits);

    let filter = state.space_search.and_then(|search| search.filter());
    let view = SpaceListView::new(state.space_list_mode, state.collapsed_groups)
        .with_filter(filter.as_deref());
    let body = Rect::new(
        workspace_area.x,
        workspace_area.y.saturating_add(WORKSPACE_HEADER_ROWS),
        workspace_area.width,
        workspace_area
            .height
            .saturating_sub(WORKSPACE_HEADER_ROWS + 1),
    );
    hits.workspace_body = body;
    let source = SpaceSource {
        endpoint_id: state.active_endpoint_id,
        snapshot: Some(snapshot),
        generation: state.active_snapshot_generation,
        collapsed_groups: state.collapsed_groups,
    };
    let sections = resolve_sections(
        state.space_layout,
        &SpaceLayoutInputs {
            config,
            mode: state.space_list_mode,
            filter: filter.as_deref(),
            snapshot_epoch: state.snapshot_epoch,
        },
        std::slice::from_ref(&source),
        &SpaceBody {
            area: body,
            machines: false,
            row_gap: config.spaces.row_gap,
        },
    );
    let section = sections.get(state.active_endpoint_id);
    let entries = section.map_or(&[][..], |section| &section.entries[..]);
    let (row_heights, gaps) = section
        .map(|section| section.heights_and_gaps(config.spaces.row_gap))
        .unwrap_or_default();
    let mut metrics = super::scroll::list_scroll_metrics(
        &row_heights,
        &gaps,
        body.height,
        *state.workspace_scroll,
    );
    if !body.is_empty() && std::mem::take(state.reveal_focused_workspace) {
        if let Some(target) = entries
            .iter()
            .position(|entry| snapshot.workspaces[entry.index].focused)
        {
            *state.workspace_scroll = super::scroll::list_scroll_start_to_reveal(
                &row_heights,
                &gaps,
                body.height,
                *state.workspace_scroll,
                target,
            );
            metrics = super::scroll::list_scroll_metrics(
                &row_heights,
                &gaps,
                body.height,
                *state.workspace_scroll,
            );
        }
    }
    hits.workspace_max_scroll = metrics.max_offset_from_bottom;
    hits.workspace_scroll_metrics = Some(metrics);
    *state.workspace_scroll = metrics
        .max_offset_from_bottom
        .saturating_sub(metrics.offset_from_bottom);
    let show_scrollbar = metrics.max_offset_from_bottom > 0 && body.width > 1;
    let content_width = body.width.saturating_sub(u16::from(show_scrollbar));
    let mut y = body.y;
    for (entry_position, entry) in entries.iter().enumerate().skip(*state.workspace_scroll) {
        let Some(workspace) = snapshot.workspaces.get(entry.index) else {
            continue;
        };
        let Some(section) = section else {
            break;
        };
        let status = section.statuses[entry_position];
        let row_height = row_heights[entry_position].min(body.height);
        if y.saturating_add(row_height) > body.bottom() {
            break;
        }
        let rect = Rect::new(body.x, y, content_width, row_height);
        let selected = state.selected_workspace_id.is_some_and(|target| {
            target.matches(state.active_endpoint_id, &workspace.workspace_id)
        });
        let dragged = state.dragged_workspace_id == Some(workspace.workspace_id.as_str());
        if selected {
            buffer.set_style(rect, Style::default().bg(palette.selection_bg));
        } else if dragged {
            buffer.set_style(rect, Style::default().bg(palette.surface1));
        } else if workspace.focused {
            buffer.set_style(rect, Style::default().bg(palette.active_row_bg));
        }
        render_workspace_rows(
            buffer,
            rect,
            status,
            config.status_indicators,
            entry,
            &section.rows[entry_position],
            workspace.focused,
            selected,
            state.selected_workspace_id.is_some(),
            dragged,
            palette,
        );
        let group_toggle =
            render_parent_group_toggle(buffer, rect, snapshot, entry, &view, palette);
        hits.workspaces.push(WorkspaceHit {
            rect,
            endpoint_id: state.active_endpoint_id.clone(),
            workspace_id: workspace.workspace_id.clone(),
            indented: entry.indented,
            group_toggle,
        });
        y = y.saturating_add(row_height + gaps[entry_position]);
    }

    if show_scrollbar {
        let track = Rect::new(body.right().saturating_sub(1), body.y, 1, body.height);
        hits.workspace_scrollbar = track;
        super::scroll::render_list_scrollbar(buffer, track, metrics, palette);
    }
    if filter.is_some() && entries.is_empty() {
        render_no_match(buffer, body, body.y, palette);
    }

    if let Some(row) = state.workspace_drop_indicator_row.filter(|row| {
        *row >= workspace_area.y.saturating_add(1)
            && *row < workspace_area.bottom().saturating_sub(1)
    }) {
        put_text(
            buffer,
            body.x,
            row,
            body.width,
            &"─".repeat(body.width as usize),
            Style::default().fg(palette.accent),
        );
    }

    let footer_y = workspace_area.bottom().saturating_sub(1);
    if config.mouse_capture {
        hits.new_workspace = Rect::new(
            workspace_area.x,
            footer_y,
            5.min(workspace_area.width),
            u16::from(workspace_area.height > 0),
        );
        put_text(
            buffer,
            workspace_area.x,
            footer_y,
            workspace_area.width,
            " new",
            Style::default().fg(palette.overlay0),
        );
        let attention = super::super::global_menu::global_menu_attention(snapshot);
        let launcher_width = if attention { 8 } else { 6 }.min(workspace_area.width);
        hits.global_launcher = Rect::new(
            workspace_area.right().saturating_sub(launcher_width),
            footer_y,
            launcher_width,
            1,
        );
        if attention {
            let start_x = workspace_area.right().saturating_sub(6);
            put_text(
                buffer,
                start_x,
                footer_y,
                2,
                "● ",
                Style::default()
                    .fg(palette.accent)
                    .add_modifier(Modifier::BOLD),
            );
            put_text(
                buffer,
                start_x.saturating_add(2),
                footer_y,
                4,
                "menu",
                Style::default().fg(palette.overlay0),
            );
        } else {
            put_right_text(
                buffer,
                workspace_area,
                footer_y,
                "menu",
                Style::default().fg(palette.overlay0),
            );
        }
    }

    super::render_agent_panel(
        buffer,
        detail_area,
        snapshot,
        config,
        &state.agent_panel,
        state.agent_scroll,
        hits,
    );

    hits.sidebar_toggle = Rect::new(
        area.right().saturating_sub(2),
        area.bottom().saturating_sub(1),
        u16::from(area.width > 1),
        u16::from(area.height > 0),
    );
    put_text(
        buffer,
        hits.sidebar_toggle.x,
        hits.sidebar_toggle.y,
        hits.sidebar_toggle.width,
        "«",
        Style::default().fg(palette.overlay0),
    );
}

pub(crate) fn workspace_entries(
    snapshot: &ClientShellSnapshot,
    collapsed_groups: &HashSet<String>,
) -> Vec<WorkspaceEntry> {
    let mut members = HashMap::<&str, Vec<usize>>::new();
    for (index, workspace) in snapshot.workspaces.iter().enumerate() {
        if let Some(worktree) = &workspace.worktree {
            members.entry(&worktree.key).or_default().push(index);
        }
    }
    let grouped = members
        .iter()
        .filter(|(_, indices)| {
            indices.iter().any(|index| {
                snapshot.workspaces[*index]
                    .worktree
                    .as_ref()
                    .is_some_and(|worktree| worktree.is_linked_worktree)
            }) && indices.iter().any(|index| {
                snapshot.workspaces[*index]
                    .worktree
                    .as_ref()
                    .is_some_and(|worktree| !worktree.is_linked_worktree)
            })
        })
        .map(|(key, _)| *key)
        .collect::<HashSet<_>>();
    let mut emitted = HashSet::<&str>::new();
    let mut entries = Vec::new();
    for (index, workspace) in snapshot.workspaces.iter().enumerate() {
        let Some(worktree) = workspace
            .worktree
            .as_ref()
            .filter(|worktree| grouped.contains(worktree.key.as_str()))
        else {
            entries.push(WorkspaceEntry::flat(index));
            continue;
        };
        if !emitted.insert(&worktree.key) {
            continue;
        }
        let Some(group_members) = members.get(worktree.key.as_str()) else {
            continue;
        };
        for parent in group_members.iter().copied().filter(|member| {
            snapshot.workspaces[*member]
                .worktree
                .as_ref()
                .is_some_and(|worktree| !worktree.is_linked_worktree)
        }) {
            entries.push(WorkspaceEntry::flat(parent));
        }
        if collapsed_groups.contains(&worktree.key) {
            if let Some(active) = group_members.iter().copied().find(|member| {
                let workspace = &snapshot.workspaces[*member];
                workspace.focused
                    && workspace
                        .worktree
                        .as_ref()
                        .is_some_and(|worktree| worktree.is_linked_worktree)
            }) {
                entries.push(WorkspaceEntry::worktree_child(active, true));
            }
            continue;
        }
        let children = group_members
            .iter()
            .copied()
            .filter(|member| {
                snapshot.workspaces[*member]
                    .worktree
                    .as_ref()
                    .is_some_and(|worktree| worktree.is_linked_worktree)
            })
            .collect::<Vec<_>>();
        for (child_index, child) in children.iter().enumerate() {
            entries.push(WorkspaceEntry::worktree_child(
                *child,
                child_index + 1 == children.len(),
            ));
        }
    }
    entries
}

fn parent_group_key(snapshot: &ClientShellSnapshot, index: usize) -> Option<String> {
    let workspace = snapshot.workspaces.get(index)?;
    let worktree = workspace.worktree.as_ref()?;
    if worktree.is_linked_worktree {
        return None;
    }
    snapshot
        .workspaces
        .iter()
        .any(|candidate| {
            candidate.worktree.as_ref().is_some_and(|candidate| {
                candidate.key == worktree.key && candidate.is_linked_worktree
            })
        })
        .then(|| worktree.key.clone())
}

pub(in crate::client::shell) fn workspace_close_is_group(
    snapshot: &ClientShellSnapshot,
    workspace: &ClientShellWorkspace,
) -> bool {
    let Some(worktree) = workspace
        .worktree
        .as_ref()
        .filter(|worktree| !worktree.is_linked_worktree)
    else {
        return false;
    };
    let mut has_child = false;
    for member in &snapshot.workspaces {
        if member.workspace_id == workspace.workspace_id {
            continue;
        }
        if let Some(candidate) = member
            .worktree
            .as_ref()
            .filter(|candidate| candidate.key == worktree.key)
        {
            if !candidate.is_linked_worktree {
                return false;
            }
            has_child = true;
        }
    }
    has_child
}

pub(in crate::client::shell) fn render_parent_group_toggle(
    buffer: &mut Buffer,
    workspace_rect: Rect,
    snapshot: &ClientShellSnapshot,
    entry: &WorkspaceEntry,
    view: &SpaceListView<'_>,
    palette: &Palette,
) -> Option<(Rect, String)> {
    let key = match view.mode {
        SpaceListMode::List => parent_group_key(snapshot, entry.index)?,
        SpaceListMode::Tree => {
            entry.tree_toggle?;
            tree_collapse_key(&snapshot.workspaces.get(entry.index)?.workspace_id)
        }
    };
    let toggle = Rect::new(
        workspace_rect.right().saturating_sub(1),
        workspace_rect.y,
        1,
        1,
    );
    put_text(
        buffer,
        toggle.x,
        toggle.y,
        toggle.width,
        if view.collapsed_groups.contains(&key) {
            "▸"
        } else {
            "▾"
        },
        Style::default().fg(palette.accent),
    );
    Some((toggle, key))
}

pub(in crate::client::shell) fn displayed_workspace_status(
    snapshot: &ClientShellSnapshot,
    workspace: &ClientShellWorkspace,
    collapsed_groups: &HashSet<String>,
) -> crate::api::schema::AgentStatus {
    let Some(worktree) = workspace
        .worktree
        .as_ref()
        .filter(|worktree| !worktree.is_linked_worktree)
    else {
        return workspace.agent_status;
    };
    if !collapsed_groups.contains(&worktree.key) {
        return workspace.agent_status;
    }
    snapshot
        .workspaces
        .iter()
        .filter(|candidate| {
            candidate.worktree.as_ref().is_some_and(|member| {
                member.key == worktree.key
                    && (member.is_linked_worktree
                        || candidate.workspace_id == workspace.workspace_id)
            })
        })
        .map(|candidate| candidate.agent_status)
        .max_by_key(|status| status_priority(*status))
        .unwrap_or(workspace.agent_status)
}

pub(in crate::client::shell) fn workspace_rows(
    workspace: &ClientShellWorkspace,
    status: crate::api::schema::AgentStatus,
    entry: &WorkspaceEntry,
    config: &SpacesSidebarConfig,
) -> Vec<Vec<crate::ui::ResolvedToken>> {
    let label = super::super::space_search::displayed_space_name(workspace, entry.worktree_child);
    let token_values = workspace.tokens.iter().cloned().collect::<HashMap<_, _>>();
    crate::ui::sidebar_space_rows(
        config,
        crate::ui::SpaceTokenContext {
            workspace: label,
            branch: workspace.branch.as_deref(),
            state_text: status_text(status),
            ahead_behind: workspace.git_ahead_behind,
            tokens: &token_values,
            suppress_git_details: entry.worktree_child,
        },
    )
}

pub(in crate::client::shell) fn render_workspace_rows(
    buffer: &mut Buffer,
    area: Rect,
    status: crate::api::schema::AgentStatus,
    indicators: crate::config::StatusIndicatorStyle,
    entry: &WorkspaceEntry,
    rows: &[SpaceRow],
    focused: bool,
    selected: bool,
    navigating: bool,
    dragged: bool,
    palette: &Palette,
) {
    for (row_index, row) in rows.iter().enumerate() {
        let y = area.y + row_index as u16;
        if y >= area.bottom() {
            break;
        }
        let mut x = area.x;
        if row.indent > 0 {
            x = put_segment(
                buffer,
                x,
                y,
                area.right(),
                &continuation_prefix(entry),
                Style::default().fg(palette.overlay0),
            )
            .saturating_add(row.indent);
        } else if entry.indented {
            x = put_segment(
                buffer,
                x,
                y,
                area.right(),
                &tree_prefix(entry, row_index),
                Style::default().fg(palette.overlay0),
            );
        } else if row_index == 0 {
            x = x.saturating_add(1);
        } else {
            x = x.saturating_add(3);
        }
        // An expanded tree parent continues its own guide down through its
        // wrapped label rows, so the line from its dot reaches the first child.
        if row_index > 0 && entry.tree_toggle == Some(false) {
            let dot_x = area.x.saturating_add(if entry.indented {
                first_row_prefix_width(entry) as u16
            } else {
                1
            });
            if dot_x < x && dot_x < area.right() {
                put_segment(
                    buffer,
                    dot_x,
                    y,
                    area.right(),
                    "│",
                    Style::default().fg(palette.overlay0),
                );
            }
        }
        let highlighted = focused || dragged;
        let workspace_style = if entry.dimmed {
            Style::default()
                .fg(palette.overlay0)
                .add_modifier(Modifier::DIM)
        } else {
            Style::default()
                .fg(if highlighted {
                    palette.text
                } else {
                    palette.subtext0
                })
                .add_modifier(if highlighted {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                })
        };
        let secondary_style = Style::default().fg(if focused {
            palette.mauve
        } else {
            palette.overlay0
        });
        let spans = crate::ui::resolved_token_spans(
            &row.tokens,
            (
                status_icon(status, indicators),
                Style::default().fg(status_color(status, palette)),
            ),
            Style::default().fg(status_color(status, palette)),
            workspace_style,
            secondary_style,
            Style::default().fg(palette.overlay1),
            palette,
            area.right().saturating_sub(2).saturating_sub(x) as usize,
        );
        Paragraph::new(Line::from(spans)).render(
            Rect::new(x, y, area.right().saturating_sub(2).saturating_sub(x), 1),
            buffer,
        );
    }

    let background = if selected {
        Some(workspace_selection_background(palette))
    } else if dragged {
        Some(palette.surface1)
    } else if focused {
        Some(workspace_active_background(palette, navigating))
    } else {
        None
    };
    if let Some(background) = background {
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                buffer[(x, y)].set_bg(background);
            }
        }
    }
}
