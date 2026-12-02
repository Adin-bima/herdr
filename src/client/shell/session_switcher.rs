//! Inline local session switcher: the `⇄ <session> ▾` row under the space list
//! title and its dropdown. This is client presentation state only; listing,
//! starting and connecting sessions happens in the client loop, which drains
//! [`ClientSessionRequest`]s from here.

use super::render::{display_width, put_right_text, put_text};
use super::*;

const NEW_SESSION_LABEL: &str = "+ new session...";

/// Work the client loop performs for the switcher, outside presentation state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClientSessionRequest {
    /// List local sessions to fill the dropdown.
    List,
    /// Show this local session, starting its server first when it is stopped.
    Switch(String),
    /// Create this local session, then show it.
    Create(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClientSessionEntry {
    pub(crate) name: String,
    pub(crate) running: bool,
    /// A server is listening but refused this client (for example permissions).
    pub(crate) unavailable: bool,
}

impl From<&crate::session::SessionInfo> for ClientSessionEntry {
    fn from(info: &crate::session::SessionInfo) -> Self {
        Self {
            name: info.name.clone(),
            running: info.running,
            unavailable: info.connection_error.is_some(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct SessionSwitcher {
    /// Display name of the local session on screen (`default` for the unnamed one).
    pub(super) current: String,
    /// Display name of the session this client was launched for (`Local`).
    home: String,
    /// The local endpoint the sidebar presents. Other local endpoints exist only while
    /// a switch connects or hands off, and are kept out of presentation.
    presented_local: ClientEndpointId,
    menu_requested: bool,
    requests: Vec<ClientSessionRequest>,
}

impl Default for SessionSwitcher {
    fn default() -> Self {
        Self {
            current: crate::session::DEFAULT_SESSION_NAME.to_owned(),
            home: crate::session::DEFAULT_SESSION_NAME.to_owned(),
            presented_local: ClientEndpointId::Local,
            menu_requested: false,
            requests: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct ClientSessionMenuOverlay {
    pub(super) entries: Vec<ClientSessionEntry>,
    pub(super) current: String,
    pub(super) x: u16,
    pub(super) y: u16,
    pub(super) highlighted: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SessionMenuItem<'a> {
    Session(&'a ClientSessionEntry),
    New,
}

impl ClientSessionMenuOverlay {
    pub(super) fn new(mut entries: Vec<ClientSessionEntry>, current: &str, x: u16, y: u16) -> Self {
        // Running sessions first; the listing order (default, then by name) is kept otherwise.
        entries.sort_by_key(|entry| !entry.running);
        let highlighted = entries
            .iter()
            .position(|entry| entry.name == current)
            .unwrap_or(0);
        Self {
            entries,
            current: current.to_owned(),
            x,
            y,
            highlighted,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len() + 1
    }

    pub(super) fn item(&self, index: usize) -> Option<SessionMenuItem<'_>> {
        match self.entries.get(index) {
            Some(entry) => Some(SessionMenuItem::Session(entry)),
            None if index == self.entries.len() => Some(SessionMenuItem::New),
            None => None,
        }
    }
}

impl ClientShellState {
    /// Names the session this client was launched for, which `Local` presents.
    pub(crate) fn set_home_session_name(&mut self, name: impl Into<String>) {
        self.sessions.home = name.into();
        self.refresh_session_name();
    }

    pub(crate) fn home_session_name(&self) -> &str {
        &self.sessions.home
    }

    #[cfg(test)]
    pub(crate) fn local_session_name(&self) -> &str {
        &self.sessions.current
    }

    fn refresh_session_name(&mut self) {
        self.sessions.current = match &self.sessions.presented_local {
            ClientEndpointId::LocalSession(name) => name.clone(),
            _ => self.sessions.home.clone(),
        };
    }

    pub(crate) fn take_session_requests(&mut self) -> Vec<ClientSessionRequest> {
        std::mem::take(&mut self.sessions.requests)
    }

    /// Opens the dropdown, or closes it when it is already open. The list arrives
    /// from the client loop through [`Self::receive_session_list`].
    pub(super) fn toggle_session_menu(&mut self, outcome: &mut ClientShellInput) {
        if matches!(self.overlay, Some(ClientShellOverlay::SessionMenu(_))) {
            self.overlay = None;
            self.sessions.menu_requested = false;
            outcome.repaint = true;
            return;
        }
        if self.overlay.is_some() {
            return;
        }
        if !self.sessions.menu_requested {
            self.sessions.menu_requested = true;
            self.sessions.requests.push(ClientSessionRequest::List);
        }
    }

    /// Returns whether the shell needs a repaint.
    pub(crate) fn receive_session_list(
        &mut self,
        sessions: Result<Vec<ClientSessionEntry>, String>,
    ) -> bool {
        if !std::mem::take(&mut self.sessions.menu_requested) {
            return false;
        }
        let entries = match sessions {
            Ok(entries) => entries,
            Err(error) => {
                return self.receive_session_notice(format!("Sessions unavailable: {error}"));
            }
        };
        if self.overlay.is_some() {
            return false;
        }
        let (x, y) = self.hits.session_menu_anchor.unwrap_or((1, 1));
        self.overlay = Some(ClientShellOverlay::SessionMenu(
            ClientSessionMenuOverlay::new(entries, &self.sessions.current, x, y),
        ));
        self.reconcile_input_source();
        true
    }

    pub(crate) fn receive_session_notice(&mut self, message: String) -> bool {
        self.push_endpoint_notice(
            ClientEndpointNoticeKind::Rejected,
            "session-switch",
            "Session",
            message,
        )
    }

    pub(super) fn move_session_menu_selection(&mut self, delta: isize) {
        let Some(ClientShellOverlay::SessionMenu(menu)) = self.overlay.as_mut() else {
            return;
        };
        menu.highlighted = (menu.highlighted as isize + delta)
            .clamp(0, menu.len().saturating_sub(1) as isize) as usize;
    }

    pub(super) fn activate_session_menu_item(
        &mut self,
        index: usize,
        outcome: &mut ClientShellInput,
    ) {
        let Some(ClientShellOverlay::SessionMenu(menu)) = self.overlay.take() else {
            return;
        };
        outcome.repaint = true;
        match menu.item(index) {
            Some(SessionMenuItem::Session(entry)) => {
                let already_shown = entry.name == self.sessions.current
                    && self.active_endpoint_id == self.sessions.presented_local;
                if !already_shown {
                    self.sessions
                        .requests
                        .push(ClientSessionRequest::Switch(entry.name.clone()));
                }
            }
            Some(SessionMenuItem::New) => {
                self.overlay = Some(ClientShellOverlay::Rename(ClientRenameOverlay {
                    title: "new session",
                    input: TextEditor::new("", true),
                    target: ClientRenameTarget::NewSession {
                        existing: menu.entries.into_iter().map(|entry| entry.name).collect(),
                    },
                }));
            }
            None => {}
        }
        self.reconcile_input_source();
    }

    /// Validates a name typed into the new-session prompt and queues its creation.
    pub(super) fn submit_new_session(&mut self, name: &str, existing: &[String]) -> bool {
        match validate_new_session_name(name, existing) {
            Ok(()) => {
                self.sessions
                    .requests
                    .push(ClientSessionRequest::Create(name.to_owned()));
                true
            }
            Err(error) => {
                self.receive_session_notice(error);
                false
            }
        }
    }

    /// The endpoints the chrome presents. A local endpoint that is only connecting or
    /// handing off for a session switch stays out until it becomes the shown session.
    pub(super) fn presented_endpoints(&self) -> &[ClientShellEndpoint] {
        let hidden = self
            .endpoints
            .iter()
            .rev()
            .take_while(|endpoint| self.endpoint_hidden(endpoint))
            .count();
        &self.endpoints[..self.endpoints.len() - hidden]
    }

    fn endpoint_hidden(&self, endpoint: &ClientShellEndpoint) -> bool {
        endpoint.endpoint_id.is_local() && endpoint.endpoint_id != self.sessions.presented_local
    }

    /// Every local endpoint the shell knows: the shown one and any switch in flight.
    pub(crate) fn local_endpoint_ids(&self) -> Vec<ClientEndpointId> {
        self.endpoints
            .iter()
            .filter(|endpoint| endpoint.endpoint_id.is_local())
            .map(|endpoint| endpoint.endpoint_id.clone())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn visible_notice_body(&self) -> Option<&str> {
        self.visible_endpoint_notice
            .as_ref()
            .map(|notice| notice.body.as_str())
    }

    pub(crate) fn presented_local_endpoint(&self) -> &ClientEndpointId {
        &self.sessions.presented_local
    }

    /// Adds a local session endpoint that connects in the background for a switch.
    pub(crate) fn add_local_session_endpoint(&mut self, endpoint_id: ClientEndpointId) {
        debug_assert!(endpoint_id.is_local());
        if self
            .endpoints
            .iter()
            .any(|endpoint| endpoint.endpoint_id == endpoint_id)
        {
            return;
        }
        let label = match &endpoint_id {
            ClientEndpointId::LocalSession(name) => name.clone(),
            _ => "Local".to_owned(),
        };
        let mut endpoint = local_endpoint();
        endpoint.endpoint_id = endpoint_id;
        endpoint.label = label;
        endpoint.status = ClientEndpointStatus::Connecting;
        self.endpoints.push(endpoint);
        self.order_local_endpoints();
    }

    /// Forgets a local endpoint the client left. The shown endpoint is never removed.
    pub(crate) fn remove_local_endpoint(&mut self, endpoint_id: &ClientEndpointId) -> bool {
        if !endpoint_id.is_local() || endpoint_id == &self.active_endpoint_id {
            return false;
        }
        let Some(index) = self
            .endpoints
            .iter()
            .position(|endpoint| &endpoint.endpoint_id == endpoint_id)
        else {
            return false;
        };
        self.retire_endpoint(endpoint_id);
        self.endpoints.remove(index);
        self.collapsed_endpoints.remove(endpoint_id);
        if &self.sessions.presented_local == endpoint_id {
            self.sessions.presented_local = self
                .endpoints
                .iter()
                .find(|endpoint| endpoint.endpoint_id.is_local())
                .map_or(ClientEndpointId::Local, |endpoint| {
                    endpoint.endpoint_id.clone()
                });
            self.refresh_session_name();
            self.order_local_endpoints();
        }
        true
    }

    /// Records that a local endpoint became the shown one.
    pub(super) fn present_local_endpoint(&mut self, endpoint_id: &ClientEndpointId) {
        if !endpoint_id.is_local() || &self.sessions.presented_local == endpoint_id {
            return;
        }
        self.sessions.presented_local = endpoint_id.clone();
        self.refresh_session_name();
        self.order_local_endpoints();
    }

    /// Keeps the presented local endpoint first and transient local endpoints last.
    pub(super) fn order_local_endpoints(&mut self) {
        let presented = self.sessions.presented_local.clone();
        let rank = |endpoint: &ClientShellEndpoint| {
            if endpoint.endpoint_id == presented {
                0
            } else if endpoint.endpoint_id.is_local() {
                2
            } else {
                1
            }
        };
        self.endpoints.sort_by_key(rank);
    }
}

pub(crate) fn validate_new_session_name(name: &str, existing: &[String]) -> Result<(), String> {
    crate::session::validate_name(name)?;
    if name.starts_with('.') {
        return Err("session name cannot start with '.'".to_owned());
    }
    if existing.iter().any(|existing| existing == name) {
        return Err(format!("session '{name}' already exists"));
    }
    Ok(())
}

/// Row under the space list title: `⇄ <session> ▾`.
pub(super) fn render_session_row(
    buffer: &mut Buffer,
    workspace_area: Rect,
    session: &str,
    menu_open: bool,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    hits.session_switcher = Rect::default();
    if workspace_area.height < 2 || workspace_area.width < 5 {
        return;
    }
    let palette = &config.palette;
    let row = Rect::new(
        workspace_area.x,
        workspace_area.y + 1,
        workspace_area.width,
        1,
    );
    // Also anchors the dropdown when a keybinding opens it without mouse capture.
    hits.session_switcher = row;
    hits.session_menu_anchor = Some((row.x, row.y.saturating_add(1)));
    let accent = Style::default().fg(palette.accent);
    put_text(buffer, row.x, row.y, 3, " ⇄ ", accent);
    let name_area = Rect::new(row.x + 3, row.y, row.width.saturating_sub(6), 1);
    put_text(
        buffer,
        name_area.x,
        row.y,
        name_area.width,
        session,
        Style::default().fg(palette.text),
    );
    let caret_x = name_area
        .x
        .saturating_add(display_width(session).min(name_area.width))
        .saturating_add(1);
    put_text(
        buffer,
        caret_x,
        row.y,
        1,
        if menu_open { "▴" } else { "▾" },
        Style::default().fg(if menu_open {
            palette.accent
        } else {
            palette.overlay0
        }),
    );
}

/// One-cell `⇄` button on the top row of the collapsed sidebar strip. The
/// dropdown opens beside the strip, at `strip_right`, so the strip stays visible.
pub(super) fn render_collapsed_session_button(
    buffer: &mut Buffer,
    row: Rect,
    strip_right: u16,
    menu_open: bool,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    hits.session_switcher = Rect::default();
    if row.is_empty() {
        return;
    }
    let palette = &config.palette;
    let button = Rect::new(row.x.saturating_add(u16::from(row.width > 1)), row.y, 1, 1);
    hits.session_switcher = button;
    hits.session_menu_anchor = Some((strip_right, row.y));
    let style = if menu_open {
        Style::default()
            .fg(palette.accent_foreground())
            .bg(palette.accent)
    } else {
        Style::default().fg(palette.accent)
    };
    put_text(buffer, button.x, button.y, 1, "⇄", style);
}

/// Longest prefix of `text` that fits `width` columns, cut without an ellipsis.
pub(super) fn clip_to_width(text: &str, width: u16) -> &str {
    let mut used = 0u16;
    for (index, ch) in text.char_indices() {
        let ch_width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0) as u16;
        if used.saturating_add(ch_width) > width {
            return &text[..index];
        }
        used = used.saturating_add(ch_width);
    }
    text
}

pub(super) fn render_session_menu(
    buffer: &mut Buffer,
    menu: &ClientSessionMenuOverlay,
    palette: &Palette,
) -> Option<super::render::OverlayRender> {
    let screen = buffer.area;
    let status_width = 8;
    let name_width = menu
        .entries
        .iter()
        .map(|entry| display_width(&entry.name))
        .max()
        .unwrap_or(0)
        .max(display_width(NEW_SESSION_LABEL).saturating_sub(3));
    // On a narrow screen the status column gives way before session names do.
    let with_status = name_width.saturating_add(status_width + 6);
    let status_width = if with_status <= screen.width {
        status_width
    } else {
        0
    };
    let width = if status_width > 0 {
        with_status.max(22)
    } else {
        name_width.saturating_add(6)
    }
    .min(screen.width.max(1));
    let height = (menu.len() as u16)
        .saturating_add(2)
        .min(screen.height.max(1));
    let x = menu
        .x
        .min(screen.x.saturating_add(screen.width.saturating_sub(width)));
    let y = menu.y.min(
        screen
            .y
            .saturating_add(screen.height.saturating_sub(height)),
    );
    let rect = Rect::new(x, y, width, height);
    let inner = super::render::panel(buffer, rect, palette.accent, palette.panel_bg)?;
    let mut rows = Vec::new();
    for index in 0..menu.len() {
        let row_y = inner.y.saturating_add(index as u16);
        if row_y >= inner.bottom() {
            break;
        }
        let row = Rect::new(inner.x, row_y, inner.width, 1);
        let highlighted = index == menu.highlighted;
        let base = if highlighted {
            Style::default()
                .fg(palette.accent_foreground())
                .bg(palette.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette.text).bg(palette.panel_bg)
        };
        buffer.set_style(row, base);
        match menu.item(index) {
            Some(SessionMenuItem::Session(entry)) => {
                let (dot, dot_color, status) = if entry.unavailable {
                    ("!", palette.red, "denied")
                } else if entry.running {
                    ("●", palette.green, "running")
                } else {
                    ("○", palette.overlay0, "stopped")
                };
                let current = entry.name == menu.current;
                let dot_style = if highlighted {
                    base
                } else {
                    Style::default().fg(dot_color).bg(palette.panel_bg)
                };
                put_text(buffer, row.x, row.y, 3, &format!(" {dot} "), dot_style);
                put_text(
                    buffer,
                    row.x + 3,
                    row.y,
                    row.width.saturating_sub(3 + status_width),
                    &entry.name,
                    base,
                );
                let status_style = if highlighted {
                    base
                } else {
                    Style::default().fg(palette.overlay0).bg(palette.panel_bg)
                };
                if status_width > 0 {
                    let status_area = Rect::new(row.x, row.y, row.width.saturating_sub(1), 1);
                    put_right_text(
                        buffer,
                        status_area,
                        row.y,
                        if current { "current" } else { status },
                        status_style,
                    );
                }
            }
            Some(SessionMenuItem::New) => {
                put_text(
                    buffer,
                    row.x,
                    row.y,
                    row.width,
                    &format!(" {NEW_SESSION_LABEL}"),
                    base,
                );
            }
            None => {}
        }
        rows.push((row, index));
    }
    Some(super::render::OverlayRender {
        area: rect,
        menu_rows: rows,
        ..Default::default()
    })
}
