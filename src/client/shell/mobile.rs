use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Paragraph, Widget},
};

use super::render::{display_width, put_segment, put_text};
use super::*;

const MOBILE_BUTTON_WIDTH: u16 = 10;

/// How the switcher lists spaces, and the cache holding their rows.
#[derive(Clone, Copy)]
pub(super) struct MobileSpaces<'a> {
    pub(super) mode: super::space_list::SpaceListMode,
    pub(super) layout: &'a super::space_layout::SpaceLayoutCache,
    pub(super) snapshot_epoch: u64,
    /// Local session shown by the `⇄ <session> ▾` row, and whether its dropdown is open.
    pub(super) session_label: &'a str,
    pub(super) session_menu_open: bool,
}

struct MobileItem {
    lines: Vec<Line<'static>>,
    background: Color,
    target: Option<ClientMobileTarget>,
}

impl MobileItem {
    fn section(label: impl Into<String>, palette: &Palette) -> Self {
        Self {
            lines: vec![Line::from(Span::styled(
                format!(" {} ", label.into()),
                Style::default()
                    .fg(palette.overlay1)
                    .bg(palette.panel_bg)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            ))],
            background: palette.panel_bg,
            target: None,
        }
    }

    fn action(label: &'static str, target: ClientMobileTarget, palette: &Palette) -> Self {
        Self {
            lines: vec![Line::from(Span::styled(
                label,
                Style::default()
                    .fg(palette.accent)
                    .bg(palette.panel_bg)
                    .add_modifier(Modifier::BOLD),
            ))],
            background: palette.panel_bg,
            target: Some(target),
        }
    }
}

pub(super) fn render_mobile_header(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    if area.is_empty() {
        return;
    }
    let palette = &config.palette;
    buffer.set_style(area, Style::default().bg(palette.panel_bg));
    let button_width = MOBILE_BUTTON_WIDTH.min(area.width);
    let button = Rect::new(
        area.right().saturating_sub(button_width),
        area.y,
        button_width,
        area.height,
    );
    hits.mobile_switch = button;
    // The keybinding opens the session dropdown under the header.
    hits.session_menu_anchor = Some((area.x, area.bottom()));
    let status_width = button.x.saturating_sub(area.x).saturating_sub(1);
    let status = Rect::new(area.x, area.y, status_width, area.height);
    render_header_status(buffer, status, snapshot, config);
    render_header_button(buffer, button, snapshot, config);
}

fn render_header_status(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
) {
    if area.is_empty() {
        return;
    }
    let palette = &config.palette;
    let Some(workspace) = snapshot.focused_workspace_id.as_deref().and_then(|id| {
        snapshot
            .workspaces
            .iter()
            .find(|workspace| workspace.workspace_id == id)
    }) else {
        put_text(
            buffer,
            area.x,
            area.y,
            area.width,
            " no workspace",
            Style::default().fg(palette.text).bg(palette.panel_bg),
        );
        return;
    };
    let tab_status = compact_tab_status(snapshot, workspace);
    let tab_width = header_tab_width(&tab_status, area.width);
    let name_width = area.width.saturating_sub(tab_width);
    put_text(
        buffer,
        area.x,
        area.y,
        name_width.min(3),
        &format!(
            " {} ",
            status_icon(workspace.agent_status, config.status_indicators)
        ),
        Style::default()
            .fg(status_color(workspace.agent_status, palette))
            .bg(palette.panel_bg),
    );
    // The layout sized the header for every label line plus the agent
    // summary; a header clipped by a short terminal ends the label with an
    // ellipsis on its last label row.
    let lines = header_label_lines(&workspace.label, name_width);
    let label_rows = usize::from(area.height.saturating_sub(1).max(1));
    for (row, line) in lines.iter().enumerate().take(label_rows) {
        let line = if row + 1 == label_rows && lines.len() > label_rows {
            crate::ui::truncate_end(
                &format!("{line} {}", lines[row + 1..].join(" ")),
                usize::from(name_width.saturating_sub(4)),
            )
        } else {
            line.clone()
        };
        put_text(
            buffer,
            area.x.saturating_add(3),
            area.y + row as u16,
            name_width.saturating_sub(3),
            &line,
            Style::default()
                .fg(palette.text)
                .bg(palette.panel_bg)
                .add_modifier(Modifier::BOLD),
        );
    }
    put_text(
        buffer,
        area.right().saturating_sub(tab_width).saturating_add(1),
        area.y,
        tab_width.saturating_sub(1),
        &tab_status,
        Style::default().fg(palette.overlay1).bg(palette.panel_bg),
    );
    if area.height > 1 {
        render_agent_summary(
            buffer,
            Rect::new(area.x, area.bottom() - 1, area.width, 1),
            snapshot,
            config,
        );
    }
}

fn header_tab_width(tab_status: &str, status_width: u16) -> u16 {
    display_width(tab_status)
        .saturating_add(1)
        .min(status_width)
}

fn header_label_lines(label: &str, name_width: u16) -> Vec<String> {
    let width = usize::from(name_width.saturating_sub(4));
    super::space_layout::wrap_label(label, width, width)
}

/// Lines the mobile header draws for the focused space's label in a header
/// `header_width` columns wide. Empty when no space is focused.
pub(super) fn mobile_header_label_lines(
    snapshot: &ClientShellSnapshot,
    header_width: u16,
) -> Vec<String> {
    let Some(workspace) = snapshot.focused_workspace_id.as_deref().and_then(|id| {
        snapshot
            .workspaces
            .iter()
            .find(|workspace| workspace.workspace_id == id)
    }) else {
        return Vec::new();
    };
    let status_width = header_width
        .saturating_sub(MOBILE_BUTTON_WIDTH.min(header_width))
        .saturating_sub(1);
    let tab_width = header_tab_width(&compact_tab_status(snapshot, workspace), status_width);
    header_label_lines(&workspace.label, status_width.saturating_sub(tab_width))
}

fn render_header_button(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
) {
    if area.is_empty() {
        return;
    }
    let palette = &config.palette;
    buffer.set_style(area, Style::default().bg(palette.surface0));
    for y in area.y..area.bottom() {
        put_text(
            buffer,
            area.x,
            y,
            1,
            "│",
            Style::default()
                .fg(palette.surface_dim)
                .bg(palette.surface0),
        );
    }
    let label_y = if area.height > 1 { area.y + 1 } else { area.y };
    let label = "switch";
    let label_width = display_width(label);
    put_text(
        buffer,
        area.x
            .saturating_add(1)
            .saturating_add(area.width.saturating_sub(1 + label_width) / 2),
        label_y,
        area.width.saturating_sub(1),
        label,
        Style::default()
            .fg(palette.text)
            .bg(palette.surface0)
            .add_modifier(Modifier::BOLD),
    );
    if snapshot
        .agents
        .iter()
        .any(|agent| agent.agent_status == crate::api::schema::AgentStatus::Blocked)
    {
        put_text(
            buffer,
            area.right().saturating_sub(1),
            area.y,
            1,
            status_icon(
                crate::api::schema::AgentStatus::Blocked,
                config.status_indicators,
            ),
            Style::default().fg(palette.red).bg(palette.surface0),
        );
    }
}

fn mobile_endpoint_state(status: ClientEndpointStatus) -> &'static str {
    match status {
        ClientEndpointStatus::Connecting => "connecting",
        ClientEndpointStatus::Online => "online",
        ClientEndpointStatus::Reconnecting => "reconnecting",
        ClientEndpointStatus::Attention => "attention",
        ClientEndpointStatus::Disabled => "disabled",
    }
}

fn compact_tab_status(snapshot: &ClientShellSnapshot, workspace: &ClientShellWorkspace) -> String {
    let tabs = snapshot
        .tabs
        .iter()
        .filter(|tab| tab.workspace_id == workspace.workspace_id)
        .collect::<Vec<_>>();
    let active = tabs
        .iter()
        .position(|tab| tab.tab_id == workspace.active_tab_id)
        .unwrap_or(0);
    let label = tabs
        .get(active)
        .map(|tab| tab.label.as_str())
        .unwrap_or("1");
    if tabs.len() <= 1 {
        format!("tab {label}")
    } else {
        format!("tab {label} · {}/{}", active + 1, tabs.len())
    }
}

fn render_agent_summary(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
) {
    use crate::api::schema::AgentStatus;
    let counts = [
        (AgentStatus::Blocked, "blocked"),
        (AgentStatus::Done, "done"),
        (AgentStatus::Working, "working"),
        (AgentStatus::Idle, "idle"),
    ]
    .map(|(status, label)| {
        (
            status,
            label,
            snapshot
                .agents
                .iter()
                .filter(|agent| agent.agent_status == status)
                .count(),
        )
    });
    let total = counts.iter().map(|(_, _, count)| count).sum::<usize>();
    let pending = counts[..3].iter().map(|(_, _, count)| count).sum::<usize>();
    if total == 0 {
        put_text(
            buffer,
            area.x,
            area.y,
            area.width,
            " no agents",
            Style::default()
                .fg(config.palette.overlay1)
                .bg(config.palette.panel_bg),
        );
        return;
    }
    if pending == 0 {
        put_text(
            buffer,
            area.x,
            area.y,
            area.width,
            " all idle",
            Style::default()
                .fg(config.palette.overlay1)
                .bg(config.palette.panel_bg),
        );
        return;
    }

    let mut x = area.x.saturating_add(1);
    let mut shown = 0usize;
    let mut omitted = false;
    for (status, label, count) in counts {
        if count == 0 {
            continue;
        }
        let symbol = match (config.status_indicators, status) {
            (crate::config::StatusIndicatorStyle::Dots, AgentStatus::Blocked) => Some("◉"),
            (crate::config::StatusIndicatorStyle::Dots, AgentStatus::Done) => Some("●"),
            (crate::config::StatusIndicatorStyle::Dots, _) => None,
            _ => Some(status_icon(status, config.status_indicators)),
        };
        let text = symbol.map_or_else(
            || format!("{count} {label}"),
            |symbol| format!("{symbol} {count} {label}"),
        );
        let separator = if shown == 0 { "" } else { " · " };
        let needed = display_width(separator).saturating_add(display_width(&text));
        if area.right().saturating_sub(x) < needed {
            omitted = true;
            break;
        }
        if !separator.is_empty() {
            x = put_segment(
                buffer,
                x,
                area.y,
                area.right(),
                separator,
                Style::default()
                    .fg(config.palette.overlay0)
                    .bg(config.palette.panel_bg),
            );
        }
        let color = if shown == 0 {
            match status {
                AgentStatus::Done => config.palette.blue,
                _ => status_color(status, &config.palette),
            }
        } else {
            config.palette.overlay1
        };
        x = put_segment(
            buffer,
            x,
            area.y,
            area.right(),
            &text,
            Style::default()
                .fg(color)
                .bg(config.palette.panel_bg)
                .add_modifier(if shown == 0 {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        );
        shown += 1;
    }
    if omitted && area.right().saturating_sub(x) >= 2 {
        put_text(
            buffer,
            x,
            area.y,
            2,
            " …",
            Style::default()
                .fg(config.palette.overlay0)
                .bg(config.palette.panel_bg),
        );
    }
}

pub(super) fn render_mobile_switcher(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
    spaces: MobileSpaces<'_>,
    selected_workspace_id: Option<&WorkspaceNavigationTarget>,
    scroll: &mut usize,
    reveal_workspace: &mut bool,
    hits: &mut ShellHitMap,
) {
    if area.is_empty() {
        return;
    }
    let palette = &config.palette;
    Clear.render(area, buffer);
    buffer.set_style(area, Style::default().bg(palette.panel_bg));
    hits.mobile_switch = Rect::default();
    if area.height <= 2 {
        *scroll = 0;
        put_text(
            buffer,
            area.x,
            area.y,
            area.width,
            &"─".repeat(usize::from(area.width)),
            Style::default()
                .fg(palette.surface_dim)
                .bg(palette.panel_bg),
        );
        return;
    }
    let header_height = area.height.min(2);
    let close_width = MOBILE_BUTTON_WIDTH.min(area.width);
    let close = Rect::new(
        area.right().saturating_sub(close_width),
        area.y,
        close_width,
        header_height,
    );
    hits.mobile_close = close;
    put_text(
        buffer,
        area.x,
        area.y,
        close.x.saturating_sub(area.x),
        " switch",
        Style::default()
            .fg(palette.text)
            .bg(palette.panel_bg)
            .add_modifier(Modifier::BOLD),
    );
    render_close_button(buffer, close, palette);
    let rule_y = area.y + header_height;
    put_text(
        buffer,
        area.x,
        rule_y,
        area.width,
        &"─".repeat(usize::from(area.width)),
        Style::default()
            .fg(palette.surface_dim)
            .bg(palette.panel_bg),
    );
    let viewport = Rect::new(
        area.x,
        rule_y.saturating_add(1),
        area.width,
        area.height.saturating_sub(header_height + 1),
    );
    if viewport.is_empty() {
        *scroll = 0;
        return;
    }

    let items = mobile_items(
        snapshot,
        endpoints,
        active_endpoint_id,
        config,
        spaces,
        selected_workspace_id,
        viewport.width.saturating_sub(1),
    );
    let total_rows = items.iter().map(|item| item.lines.len()).sum::<usize>();
    let max_scroll = total_rows.saturating_sub(usize::from(viewport.height));
    *scroll = (*scroll).min(max_scroll);
    if *reveal_workspace {
        if let Some(selected_workspace_id) = selected_workspace_id {
            let mut start = 0usize;
            for item in &items {
                let end = start.saturating_add(item.lines.len());
                if matches!(
                    item.target.as_ref(),
                    Some(ClientMobileTarget::Workspace {
                        endpoint_id,
                        workspace_id,
                    }) if selected_workspace_id.matches(endpoint_id, workspace_id)
                ) {
                    if start < *scroll {
                        *scroll = start;
                    } else if end > (*scroll).saturating_add(usize::from(viewport.height)) {
                        *scroll = end
                            .saturating_sub(usize::from(viewport.height))
                            .min(max_scroll);
                    }
                    break;
                }
                start = end;
            }
        }
        *reveal_workspace = false;
    }
    hits.mobile_max_scroll = max_scroll;
    let content = if viewport.width > 1 {
        Rect::new(
            viewport.x + 1,
            viewport.y,
            viewport.width - 1,
            viewport.height,
        )
    } else {
        Rect::default()
    };
    if max_scroll > 0 {
        render_left_scrollbar(buffer, viewport, total_rows, *scroll, palette);
    }
    if content.is_empty() {
        return;
    }

    let viewport_start = *scroll;
    let viewport_end = viewport_start.saturating_add(usize::from(viewport.height));
    let mut document_row = 0usize;
    for item in items {
        let item_start = document_row;
        let item_end = item_start.saturating_add(item.lines.len());
        let visible_start = item_start.max(viewport_start);
        let visible_end = item_end.min(viewport_end);
        if visible_start < visible_end {
            let y = viewport.y + u16::try_from(visible_start - viewport_start).unwrap_or(u16::MAX);
            let height = u16::try_from(visible_end - visible_start).unwrap_or(u16::MAX);
            let rect = Rect::new(content.x, y, content.width, height);
            buffer.set_style(rect, Style::default().bg(item.background));
            for row in visible_start..visible_end {
                let line = item.lines[row - item_start].clone();
                Paragraph::new(line).render(
                    Rect::new(
                        content.x,
                        viewport.y + u16::try_from(row - viewport_start).unwrap_or(u16::MAX),
                        content.width,
                        1,
                    ),
                    buffer,
                );
            }
            if let Some(target) = item.target {
                if target == ClientMobileTarget::Session {
                    hits.session_menu_anchor = Some((rect.x, rect.bottom()));
                }
                hits.mobile_targets.push((rect, target));
            }
        }
        document_row = item_end;
    }
}

fn render_close_button(buffer: &mut Buffer, area: Rect, palette: &Palette) {
    if area.is_empty() {
        return;
    }
    buffer.set_style(area, Style::default().bg(palette.surface0));
    for y in area.y..area.bottom() {
        put_text(
            buffer,
            area.x,
            y,
            1,
            "│",
            Style::default()
                .fg(palette.surface_dim)
                .bg(palette.surface0),
        );
    }
    let label_width = 5;
    let label_x = area
        .x
        .saturating_add(1)
        .saturating_add(area.width.saturating_sub(1 + label_width) / 2);
    put_text(
        buffer,
        label_x,
        area.y,
        area.width.saturating_sub(1),
        "close",
        Style::default()
            .fg(palette.overlay1)
            .bg(palette.surface0)
            .add_modifier(Modifier::BOLD),
    );
    if area.height > 1 {
        put_text(
            buffer,
            area.x.saturating_add(area.width / 2),
            area.y + 1,
            1,
            "×",
            Style::default()
                .fg(palette.text)
                .bg(palette.surface0)
                .add_modifier(Modifier::BOLD),
        );
    }
}

fn mobile_items(
    snapshot: &ClientShellSnapshot,
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
    spaces: MobileSpaces<'_>,
    selected_workspace_id: Option<&WorkspaceNavigationTarget>,
    content_width: u16,
) -> Vec<MobileItem> {
    let palette = &config.palette;
    let mut items = Vec::new();
    if endpoints.len() > 1 {
        items.push(MobileItem::section("machines", palette));
        for endpoint in endpoints {
            let background = palette.panel_bg;
            let (symbol, state, color) = endpoint_status_presentation(endpoint.status, palette);
            items.push(MobileItem {
                lines: vec![
                    Line::from(vec![
                        Span::styled("  ", Style::default().bg(background)),
                        Span::styled(symbol, Style::default().fg(color).bg(background)),
                        Span::styled(
                            format!(" {}", endpoint.label),
                            Style::default()
                                .fg(palette.text)
                                .bg(background)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]),
                    Line::from(Span::styled(
                        format!("    {state}"),
                        Style::default().fg(palette.overlay0).bg(background),
                    )),
                ],
                background,
                target: Some(ClientMobileTarget::Machine(endpoint.endpoint_id.clone())),
            });
        }
    }
    let agents = super::aggregate_navigation::aggregate_agent_rows(
        endpoints,
        active_endpoint_id,
        config.agent_panel_sort,
    );
    let agent_view_label = snapshot.agent_view_label.as_deref();
    if !agents.is_empty() || agent_view_label.is_some() {
        let title = agent_view_label
            .map(|label| format!("agents · {label}"))
            .unwrap_or_else(|| "agents".to_owned());
        items.push(MobileItem::section(title, palette));
        if agents.is_empty() {
            items.push(MobileItem {
                lines: vec![Line::from(Span::styled(
                    "  no matching agents",
                    Style::default()
                        .fg(palette.overlay0)
                        .bg(palette.panel_bg)
                        .add_modifier(Modifier::DIM),
                ))],
                background: palette.panel_bg,
                target: None,
            });
        }
        for row in agents {
            let endpoint = row.endpoint;
            let agent = row.agent;
            let workspace = endpoint
                .snapshot
                .workspaces
                .iter()
                .find(|workspace| workspace.workspace_id == agent.workspace_id);
            let tab = endpoint
                .snapshot
                .tabs
                .iter()
                .find(|tab| tab.tab_id == agent.tab_id);
            let agent_label = agent
                .display_agent
                .as_deref()
                .or(agent.name.as_deref())
                .or(agent.agent.as_deref())
                .unwrap_or("agent");
            let primary = workspace
                .map(|workspace| workspace.label.as_str())
                .unwrap_or(agent_label);
            let mut detail = Vec::new();
            let workspace_tab_count = endpoint
                .snapshot
                .tabs
                .iter()
                .filter(|candidate| candidate.workspace_id == agent.workspace_id)
                .count();
            if let Some(tab) = tab.filter(|tab| tab.custom_label || workspace_tab_count > 1) {
                detail.push(tab.label.clone());
            }
            let status_key = status_text(agent.agent_status);
            detail.push(
                agent
                    .state_labels
                    .iter()
                    .find(|(key, _)| key == status_key)
                    .map(|(_, label)| label.clone())
                    .unwrap_or_else(|| {
                        if agent.agent_status == crate::api::schema::AgentStatus::Unknown {
                            "idle".to_owned()
                        } else {
                            status_key.to_owned()
                        }
                    }),
            );
            detail.push(agent_label.to_owned());
            if endpoint.stale() {
                detail.push(mobile_endpoint_state(endpoint.status).to_owned());
            }
            let background = if endpoint.endpoint_id == active_endpoint_id && agent.focused {
                palette.surface_dim
            } else {
                palette.panel_bg
            };
            let foreground = if endpoint.stale() {
                palette.overlay0
            } else {
                palette.text
            };
            let dim = if endpoint.stale() {
                Modifier::DIM
            } else {
                Modifier::empty()
            };
            items.push(MobileItem {
                lines: vec![
                    Line::from(vec![
                        Span::styled("  ", Style::default().bg(background)),
                        Span::styled(
                            status_icon(agent.agent_status, config.status_indicators),
                            Style::default()
                                .fg(if endpoint.stale() {
                                    palette.overlay0
                                } else {
                                    status_color(agent.agent_status, palette)
                                })
                                .bg(background)
                                .add_modifier(dim),
                        ),
                        Span::styled(" ", Style::default().bg(background)),
                        Span::styled(
                            crate::ui::truncate_end(
                                &format!("{} · {primary}", endpoint.label),
                                usize::from(content_width.saturating_sub(5)),
                            ),
                            Style::default()
                                .fg(foreground)
                                .bg(background)
                                .add_modifier(Modifier::BOLD | dim),
                        ),
                    ]),
                    Line::from(Span::styled(
                        crate::ui::truncate_end(
                            &format!("  {}", detail.join(" · ")),
                            usize::from(content_width),
                        ),
                        Style::default()
                            .fg(palette.overlay0)
                            .bg(background)
                            .add_modifier(dim),
                    )),
                ],
                background,
                target: Some(ClientMobileTarget::Agent {
                    endpoint_id: endpoint.endpoint_id.clone(),
                    pane_id: agent.pane_id.clone(),
                }),
            });
        }
    }

    items.push(MobileItem::section("spaces", palette));
    items.push(mobile_session_item(
        spaces.session_label,
        spaces.session_menu_open,
        content_width,
        palette,
    ));
    items.push(MobileItem::action(
        "  + new workspace",
        ClientMobileTarget::NewWorkspace,
        palette,
    ));
    for endpoint in super::aggregate_navigation::cached_endpoint_snapshots(endpoints) {
        let key = super::space_layout::mobile_space_key(
            config,
            spaces.mode,
            spaces.snapshot_epoch,
            &endpoints[endpoint.endpoint_index],
            endpoint.snapshot,
            content_width,
        );
        let section = match spaces
            .layout
            .mobile_section(endpoint.endpoint_id, &key, endpoint.label)
        {
            Some(section) => std::borrow::Cow::Borrowed(section),
            None => {
                super::space_layout::record_uncached_build();
                std::borrow::Cow::Owned(mobile_space_section(
                    key,
                    endpoint.label,
                    endpoint.snapshot,
                ))
            }
        };
        for (entry, label_lines) in section.entries.iter().zip(&section.labels) {
            let Some(workspace) = endpoint.snapshot.workspaces.get(entry.index) else {
                continue;
            };
            let selected = selected_workspace_id.is_some_and(|target| {
                target.matches(endpoint.endpoint_id, &workspace.workspace_id)
            });
            let background = if selected {
                if palette.surface0 == ratatui::style::Color::Reset {
                    palette.active_row_bg
                } else {
                    palette.surface0
                }
            } else if endpoint.endpoint_id == active_endpoint_id && workspace.focused {
                if selected_workspace_id.is_some()
                    && palette.surface0 == ratatui::style::Color::Reset
                {
                    palette.panel_bg
                } else {
                    palette.surface_dim
                }
            } else {
                palette.panel_bg
            };
            let connector = mobile_space_prefix(entry, 0);
            let branch = workspace.branch.as_deref().unwrap_or("shell");
            let detail_prefix = mobile_space_prefix(entry, 1);
            let dim = if endpoint.stale() {
                Modifier::DIM
            } else {
                Modifier::empty()
            };
            let foreground = if endpoint.stale() {
                palette.overlay0
            } else {
                palette.text
            };
            let status = if endpoint.stale() {
                palette.overlay0
            } else {
                status_color(workspace.agent_status, palette)
            };
            let stale_detail = if endpoint.stale() {
                format!(" · {}", mobile_endpoint_state(endpoint.status))
            } else {
                String::new()
            };
            let icon = status_icon(workspace.agent_status, config.status_indicators);
            let label_style = Style::default()
                .fg(foreground)
                .bg(background)
                .add_modifier(Modifier::BOLD | dim);
            let guide_style = Style::default()
                .fg(palette.overlay0)
                .bg(background)
                .add_modifier(dim);
            // Continuation lines start under the label, after the connector and icon.
            let label_column =
                usize::from(display_width(&connector)) + usize::from(display_width(icon)) + 1;
            let mut label_lines = label_lines.iter();
            let mut lines = vec![Line::from(vec![
                Span::styled(connector, guide_style),
                Span::styled(
                    icon,
                    Style::default().fg(status).bg(background).add_modifier(dim),
                ),
                Span::styled(" ", Style::default().bg(background)),
                Span::styled(label_lines.next().cloned().unwrap_or_default(), label_style),
            ])];
            lines.extend(label_lines.map(|line| {
                Line::from(vec![
                    Span::styled(format!("{detail_prefix:<label_column$}"), guide_style),
                    Span::styled(line.clone(), label_style),
                ])
            }));
            lines.push(Line::from(Span::styled(
                crate::ui::truncate_end(
                    &format!(
                        "{detail_prefix}{branch} · {}{stale_detail}",
                        compact_tab_status(endpoint.snapshot, workspace)
                    ),
                    usize::from(content_width),
                ),
                guide_style,
            )));
            items.push(MobileItem {
                lines,
                background,
                target: Some(ClientMobileTarget::Workspace {
                    endpoint_id: endpoint.endpoint_id.clone(),
                    workspace_id: workspace.workspace_id.clone(),
                }),
            });
        }
    }

    if let Some(workspace_id) = snapshot.focused_workspace_id.as_deref() {
        items.push(MobileItem::section("tabs", palette));
        items.push(MobileItem::action(
            "  + new tab",
            ClientMobileTarget::NewTab,
            palette,
        ));
        for (index, tab) in snapshot
            .tabs
            .iter()
            .filter(|tab| tab.workspace_id == workspace_id)
            .enumerate()
        {
            let background = if tab.focused {
                palette.surface_dim
            } else {
                palette.panel_bg
            };
            let label = if tab.custom_label {
                format!("{} · {}", index + 1, tab.label)
            } else {
                format!("tab {}", tab.label)
            };
            let label = format!(
                "  {}",
                crate::ui::truncate_end(&label, usize::from(content_width.saturating_sub(3)),)
            );
            items.push(MobileItem {
                lines: vec![Line::from(Span::styled(
                    label,
                    Style::default()
                        .fg(palette.text)
                        .bg(background)
                        .add_modifier(Modifier::BOLD),
                ))],
                background,
                target: Some(ClientMobileTarget::Tab {
                    endpoint_id: active_endpoint_id.clone(),
                    tab_id: tab.tab_id.clone(),
                }),
            });
        }
    }

    items.push(MobileItem::section("menu", palette));
    for (index, (label, _)) in super::global_menu::global_menu_items(snapshot)
        .into_iter()
        .enumerate()
    {
        items.push(MobileItem {
            lines: vec![Line::from(Span::styled(
                format!("  {label}"),
                Style::default().fg(palette.overlay1).bg(palette.panel_bg),
            ))],
            background: palette.panel_bg,
            target: Some(ClientMobileTarget::Menu(index)),
        });
    }
    items
}

/// `  ⇄ <session> ▾` above the space list; a long name is clipped so the caret
/// stays visible.
fn mobile_session_item(
    session: &str,
    menu_open: bool,
    content_width: u16,
    palette: &Palette,
) -> MobileItem {
    let background = palette.panel_bg;
    let name = super::session_switcher::clip_to_width(session, content_width.saturating_sub(6));
    MobileItem {
        lines: vec![Line::from(vec![
            Span::styled("  ⇄ ", Style::default().fg(palette.accent).bg(background)),
            Span::styled(
                name.to_owned(),
                Style::default()
                    .fg(palette.text)
                    .bg(background)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                if menu_open { " ▴" } else { " ▾" },
                Style::default()
                    .fg(if menu_open {
                        palette.accent
                    } else {
                        palette.overlay0
                    })
                    .bg(background),
            ),
        ])],
        background,
        target: Some(ClientMobileTarget::Session),
    }
}

/// Connector before a mobile space row; mobile rows sit one column further
/// left than the sidebar.
fn mobile_space_prefix(entry: &WorkspaceEntry, row_index: usize) -> String {
    if entry.indented {
        super::space_list::tree_prefix(entry, row_index).split_off(1)
    } else {
        String::from("  ")
    }
}

/// Space rows of one machine in the mobile switcher, labels wrapped to the
/// key's content width.
pub(super) fn mobile_space_section(
    key: super::space_layout::SpaceLayoutKey,
    endpoint_label: &str,
    snapshot: &ClientShellSnapshot,
) -> super::space_layout::MobileSection {
    let no_collapsed_groups = HashSet::new();
    let view = super::space_list::SpaceListView::new(key.mode, &no_collapsed_groups);
    // Mobile rows sit one column left of the sidebar; the label follows the
    // icon and a space.
    let max_depth = super::space_layout::max_drawn_depth(usize::from(key.content_width) + 1, 3);
    let entries = super::space_list::space_entries(snapshot, &view)
        .into_iter()
        .map(|entry| {
            if entry.indented {
                super::space_list::with_drawn_depth(&entry, max_depth)
            } else {
                entry
            }
        })
        .collect::<Vec<_>>();
    let labels = entries
        .iter()
        .map(|entry| {
            let Some(workspace) = snapshot.workspaces.get(entry.index) else {
                return Vec::new();
            };
            let name = super::space_search::displayed_space_name(workspace, entry.worktree_child);
            let name_width =
                usize::from(key.content_width.saturating_sub(
                    display_width(&mobile_space_prefix(entry, 0)).saturating_add(3),
                ));
            super::space_layout::wrap_label(
                &format!("{endpoint_label} · {name}"),
                name_width,
                name_width,
            )
        })
        .collect();
    super::space_layout::MobileSection {
        key,
        endpoint_label: endpoint_label.to_owned(),
        entries,
        labels,
    }
}

impl ClientShellState {
    pub(super) fn handle_mobile_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        outcome: &mut ClientShellInput,
    ) -> bool {
        let mobile = self
            .last_composed_size
            .is_some_and(|(cols, rows)| !self.layout(cols, rows).mobile_header.is_empty());
        if !mobile || self.overlay.is_some() {
            return false;
        }
        use crossterm::event::{MouseButton, MouseEventKind};
        let point = (mouse.column, mouse.row);
        if self.mode != ClientShellMode::Navigate {
            if matches!(
                self.mode,
                ClientShellMode::Terminal | ClientShellMode::Resize
            ) && mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && super::contains(self.hits.mobile_switch, point)
            {
                self.mobile_switcher_scroll = 0;
                self.reveal_mobile_workspace = false;
                self.pending_workspace_highlight = None;
                self.mode = ClientShellMode::Navigate;
                self.navigate_workspace_id = self.focused_navigation_target();
                outcome.repaint = true;
                return true;
            }
            return false;
        }

        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.mobile_switcher_scroll = self.mobile_switcher_scroll.saturating_sub(2);
                outcome.repaint = true;
                return true;
            }
            MouseEventKind::ScrollDown => {
                self.mobile_switcher_scroll = self
                    .mobile_switcher_scroll
                    .saturating_add(2)
                    .min(self.hits.mobile_max_scroll);
                outcome.repaint = true;
                return true;
            }
            MouseEventKind::Down(MouseButton::Left) => {}
            _ => return true,
        }

        if super::contains(self.hits.mobile_close, point) {
            self.mode = ClientShellMode::Terminal;
            self.navigate_workspace_id = None;
            outcome.repaint = true;
            return true;
        }
        let target = self
            .hits
            .mobile_targets
            .iter()
            .find(|(rect, _)| super::contains(*rect, point))
            .map(|(_, target)| target.clone());
        match target {
            Some(ClientMobileTarget::Machine(endpoint_id)) => {
                if endpoint_id == self.active_endpoint_id {
                    self.mode = ClientShellMode::Terminal;
                    self.navigate_workspace_id = None;
                    if endpoint_id.is_local() {
                        self.activate_endpoint(endpoint_id, outcome);
                    }
                } else if self.activate_endpoint(endpoint_id, outcome) {
                    self.mode = ClientShellMode::Terminal;
                    self.navigate_workspace_id = None;
                }
            }
            Some(ClientMobileTarget::NewWorkspace) => {
                self.mobile_switcher_suspended = true;
                self.record_binding(
                    crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorkspace),
                    outcome,
                );
            }
            Some(ClientMobileTarget::Workspace {
                endpoint_id,
                workspace_id,
            }) => {
                if self.focus_or_activate(
                    endpoint_id,
                    ClientEndpointFocusTarget::Workspace(workspace_id),
                    outcome,
                ) {
                    self.mode = ClientShellMode::Terminal;
                    self.navigate_workspace_id = None;
                }
            }
            Some(ClientMobileTarget::Agent {
                endpoint_id,
                pane_id,
            }) => {
                if self.focus_or_activate(
                    endpoint_id,
                    ClientEndpointFocusTarget::Pane(pane_id),
                    outcome,
                ) {
                    self.mode = ClientShellMode::Terminal;
                    self.navigate_workspace_id = None;
                }
            }
            Some(ClientMobileTarget::Tab {
                endpoint_id,
                tab_id,
            }) => {
                if self.focus_or_activate(
                    endpoint_id,
                    ClientEndpointFocusTarget::Tab(tab_id),
                    outcome,
                ) {
                    self.mode = ClientShellMode::Terminal;
                    self.navigate_workspace_id = None;
                }
            }
            Some(ClientMobileTarget::NewTab) => {
                self.mobile_switcher_suspended = true;
                self.record_binding(
                    crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewTab),
                    outcome,
                );
            }
            Some(ClientMobileTarget::Session) => {
                // The switcher stays open behind the dropdown.
                self.toggle_session_menu(outcome);
            }
            Some(ClientMobileTarget::Menu(index)) => {
                let actionable = self.snapshot.as_deref().is_some_and(|snapshot| {
                    super::global_menu::global_menu_items(snapshot)
                        .get(index)
                        .is_some_and(|(_, action)| {
                            *action != super::global_menu::ClientGlobalMenuAction::WhatsNew
                                || snapshot.release_notes.is_some()
                        })
                });
                if actionable {
                    self.mobile_switcher_suspended = true;
                    self.activate_global_menu_item(index, outcome);
                }
            }
            None => {}
        }
        outcome.repaint = true;
        true
    }
}

fn render_left_scrollbar(
    buffer: &mut Buffer,
    viewport: Rect,
    total_rows: usize,
    scroll: usize,
    palette: &Palette,
) {
    if viewport.is_empty() {
        return;
    }
    let metrics = crate::pane::ScrollMetrics {
        offset_from_bottom: total_rows
            .saturating_sub(usize::from(viewport.height))
            .saturating_sub(scroll),
        max_offset_from_bottom: total_rows.saturating_sub(usize::from(viewport.height)),
        viewport_rows: usize::from(viewport.height),
    };
    let track = Rect::new(viewport.x, viewport.y, 1, viewport.height);
    for y in track.y..track.bottom() {
        put_text(
            buffer,
            track.x,
            y,
            1,
            "│",
            Style::default()
                .fg(palette.surface_dim)
                .bg(palette.panel_bg),
        );
    }
    if let Some(thumb) = crate::ui::scrollbar_thumb(metrics, track) {
        for y in thumb.top..thumb.top.saturating_add(thumb.len) {
            put_text(
                buffer,
                track.x,
                y,
                1,
                "▌",
                Style::default().fg(palette.accent).bg(palette.panel_bg),
            );
        }
    }
}
