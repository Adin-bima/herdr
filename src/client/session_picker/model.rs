//! Pure state model for the launch session picker. No terminal I/O.

use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};

use crate::session::{validate_name, SessionInfo, DEFAULT_SESSION_NAME};

const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerSessionStatus {
    Running,
    Stopped,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickerSession {
    pub name: String,
    pub status: PickerSessionStatus,
}

impl From<&SessionInfo> for PickerSession {
    fn from(info: &SessionInfo) -> Self {
        let status = if info.connection_error.is_some() {
            PickerSessionStatus::Unavailable
        } else if info.running {
            PickerSessionStatus::Running
        } else {
            PickerSessionStatus::Stopped
        };
        Self {
            name: info.name.clone(),
            status,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickerOptions {
    /// Session whose row starts selected (`HERDR_SESSION` / pane session).
    pub preselect: Option<String>,
    /// Session named by `HERDR_SESSION`, without any fallback.
    pub current: Option<String>,
    /// Some only inside a herdr pane.
    pub inside_session: Option<String>,
    /// False inside a pane unless nested attach is allowed.
    pub attach_allowed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerRow<'a> {
    Session(&'a PickerSession),
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerAction {
    MoveUp,
    MoveDown,
    Activate,
    New,
    Stop,
    Delete,
    Rename,
    Filter,
    Quit,
}

/// Right-click menu entries, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerMenuItem {
    Attach,
    Stop,
    Delete,
    Rename,
}

const MENU_ITEMS: [PickerMenuItem; 4] = [
    PickerMenuItem::Attach,
    PickerMenuItem::Stop,
    PickerMenuItem::Delete,
    PickerMenuItem::Rename,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NamePurpose {
    New,
    Rename { from: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PickerConfirm {
    Stop { name: String },
    Delete { name: String, running: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PickerMode {
    Browse,
    Filter,
    NameInput { purpose: NamePurpose, input: String },
    Confirm(PickerConfirm),
    Menu { x: u16, y: u16, highlighted: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PickerMessage {
    Info(String),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerHit {
    Row(usize),
    MenuItem(PickerMenuItem),
    ConfirmYes,
    ConfirmNo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PickerEffect {
    None,
    Quit,
    Attach(String),
    Stop(String),
    Delete { name: String, stop_first: bool },
    Rename { from: String, to: String },
}

pub(crate) fn browse_action(key: &KeyEvent) -> Option<PickerAction> {
    if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return None;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('c') => Some(PickerAction::Quit),
            _ => None,
        };
    }
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => Some(PickerAction::MoveUp),
        KeyCode::Down | KeyCode::Char('j') => Some(PickerAction::MoveDown),
        KeyCode::Enter => Some(PickerAction::Activate),
        KeyCode::Char('n') => Some(PickerAction::New),
        KeyCode::Char('s') => Some(PickerAction::Stop),
        KeyCode::Char('d') => Some(PickerAction::Delete),
        KeyCode::Char('r') => Some(PickerAction::Rename),
        KeyCode::Char('/') => Some(PickerAction::Filter),
        KeyCode::Char('q') | KeyCode::Esc => Some(PickerAction::Quit),
        _ => None,
    }
}

pub(crate) fn validate_picker_name(name: &str, sessions: &[PickerSession]) -> Result<(), String> {
    validate_name(name)?;
    if name.starts_with('.') {
        return Err("session name cannot start with '.'".to_string());
    }
    if sessions.iter().any(|s| s.name == name) {
        return Err(format!("session '{name}' already exists"));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct PickerState {
    sessions: Vec<PickerSession>,
    options: PickerOptions,
    filter: String,
    selected: usize,
    scroll: usize,
    viewport_rows: usize,
    mode: PickerMode,
    message: Option<PickerMessage>,
    last_click: Option<(usize, Instant)>,
}

impl PickerState {
    pub(crate) fn new(sessions: Vec<PickerSession>, options: PickerOptions) -> Self {
        let mut state = Self {
            sessions,
            options,
            filter: String::new(),
            selected: 0,
            scroll: 0,
            viewport_rows: 10,
            mode: PickerMode::Browse,
            message: None,
            last_click: None,
        };
        if let Some(name) = state.options.preselect.clone() {
            state.select_name(&name);
        }
        state.fix_scroll();
        state
    }

    fn visible_sessions(&self) -> impl Iterator<Item = &PickerSession> {
        let needle = self.filter.to_lowercase();
        self.sessions
            .iter()
            .filter(move |s| needle.is_empty() || s.name.to_lowercase().contains(&needle))
    }

    fn row_count(&self) -> usize {
        self.visible_sessions().count() + 1
    }

    pub(crate) fn visible_rows(&self) -> Vec<PickerRow<'_>> {
        self.visible_sessions()
            .map(PickerRow::Session)
            .chain(std::iter::once(PickerRow::New))
            .collect()
    }

    pub(crate) fn current(&self) -> Option<&str> {
        self.options.current.as_deref()
    }

    pub(crate) fn selected(&self) -> usize {
        self.selected
    }

    pub(crate) fn scroll(&self) -> usize {
        self.scroll
    }

    pub(crate) fn mode(&self) -> &PickerMode {
        &self.mode
    }

    pub(crate) fn filter(&self) -> &str {
        &self.filter
    }

    pub(crate) fn message(&self) -> Option<&PickerMessage> {
        self.message.as_ref()
    }

    pub(crate) fn set_message(&mut self, message: PickerMessage) {
        self.message = Some(message);
    }

    pub(crate) fn set_viewport_rows(&mut self, rows: usize) {
        self.viewport_rows = rows;
        self.fix_scroll();
    }

    fn selected_session(&self) -> Option<&PickerSession> {
        self.visible_sessions().nth(self.selected)
    }

    fn selected_name(&self) -> Option<String> {
        self.selected_session().map(|s| s.name.clone())
    }

    fn fix_scroll(&mut self) {
        let len = self.row_count();
        self.selected = self.selected.min(len - 1);
        let viewport = self.viewport_rows.max(1);
        let max_scroll = len.saturating_sub(viewport);
        self.scroll = self.scroll.min(max_scroll);
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + viewport {
            self.scroll = self.selected + 1 - viewport;
        }
    }

    pub(crate) fn replace_sessions(&mut self, sessions: Vec<PickerSession>) {
        let name = self.selected_name();
        let was_new = name.is_none();
        self.sessions = sessions;
        match name {
            Some(name) => {
                self.select_name(&name);
            }
            None if was_new => self.selected = self.row_count() - 1,
            None => {}
        }
        self.fix_scroll();
    }

    pub(crate) fn select_name(&mut self, name: &str) -> bool {
        let position = self.visible_sessions().position(|s| s.name == name);
        match position {
            Some(index) => {
                self.selected = index;
                self.fix_scroll();
                true
            }
            None => false,
        }
    }

    /// After the filter text changed: keep the selection by name when still
    /// visible, else the New row if nothing matches, else row 0.
    fn refilter(&mut self, previous: Option<String>) {
        let kept = previous.is_some_and(|name| self.select_name(&name));
        if !kept {
            self.selected = if self.visible_sessions().next().is_none() {
                self.row_count() - 1
            } else {
                0
            };
        }
        self.fix_scroll();
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> PickerEffect {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return PickerEffect::None;
        }
        let effect = match self.mode.clone() {
            PickerMode::Browse => {
                self.message = None;
                match browse_action(&key) {
                    Some(action) => self.run_action(action),
                    None => PickerEffect::None,
                }
            }
            PickerMode::Filter => self.key_filter(&key),
            PickerMode::NameInput { purpose, input } => self.key_name_input(&key, purpose, input),
            PickerMode::Confirm(confirm) => self.key_confirm(&key, confirm),
            PickerMode::Menu { x, y, highlighted } => self.key_menu(&key, x, y, highlighted),
        };
        self.fix_scroll();
        effect
    }

    fn move_selection(&mut self, down: bool) {
        let len = self.row_count();
        self.selected = if down {
            (self.selected + 1) % len
        } else {
            (self.selected + len - 1) % len
        };
    }

    fn run_action(&mut self, action: PickerAction) -> PickerEffect {
        match action {
            PickerAction::MoveUp => {
                self.move_selection(false);
                PickerEffect::None
            }
            PickerAction::MoveDown => {
                self.move_selection(true);
                PickerEffect::None
            }
            PickerAction::Quit => PickerEffect::Quit,
            PickerAction::Filter => {
                self.mode = PickerMode::Filter;
                PickerEffect::None
            }
            PickerAction::New => self.open_new(),
            PickerAction::Activate => match self.selected_name() {
                Some(name) => self.attach(name),
                None => self.open_new(),
            },
            PickerAction::Stop => self.action_stop(),
            PickerAction::Delete => self.action_delete(),
            PickerAction::Rename => self.action_rename(),
        }
    }

    fn attach(&mut self, name: String) -> PickerEffect {
        if self.options.attach_allowed {
            PickerEffect::Attach(name)
        } else {
            self.message = Some(PickerMessage::Error("detach from herdr first".to_string()));
            PickerEffect::None
        }
    }

    fn open_new(&mut self) -> PickerEffect {
        let input = if !self.filter.is_empty() {
            self.filter.clone()
        } else if self.sessions.is_empty() {
            DEFAULT_SESSION_NAME.to_string()
        } else {
            String::new()
        };
        self.mode = PickerMode::NameInput {
            purpose: NamePurpose::New,
            input,
        };
        PickerEffect::None
    }

    fn error(&mut self, text: impl Into<String>) -> PickerEffect {
        self.message = Some(PickerMessage::Error(text.into()));
        PickerEffect::None
    }

    fn action_stop(&mut self) -> PickerEffect {
        let Some(session) = self.selected_session().cloned() else {
            return PickerEffect::None;
        };
        if session.status != PickerSessionStatus::Running {
            self.message = Some(PickerMessage::Info(format!(
                "'{}' is not running",
                session.name
            )));
            return PickerEffect::None;
        }
        if self.options.inside_session.as_deref() == Some(session.name.as_str()) {
            self.mode = PickerMode::Confirm(PickerConfirm::Stop { name: session.name });
            return PickerEffect::None;
        }
        PickerEffect::Stop(session.name)
    }

    fn action_delete(&mut self) -> PickerEffect {
        let Some(session) = self.selected_session().cloned() else {
            return PickerEffect::None;
        };
        if self.options.inside_session.as_deref() == Some(session.name.as_str()) {
            return self.error("detach from herdr first");
        }
        if session.name == DEFAULT_SESSION_NAME {
            return self.error("cannot delete the default session");
        }
        self.mode = PickerMode::Confirm(PickerConfirm::Delete {
            running: session.status == PickerSessionStatus::Running,
            name: session.name,
        });
        PickerEffect::None
    }

    fn action_rename(&mut self) -> PickerEffect {
        let Some(session) = self.selected_session().cloned() else {
            return PickerEffect::None;
        };
        if session.name == DEFAULT_SESSION_NAME {
            return self.error("cannot rename the default session");
        }
        if session.status == PickerSessionStatus::Running {
            return self.error(format!("stop '{}' before renaming", session.name));
        }
        self.mode = PickerMode::NameInput {
            purpose: NamePurpose::Rename {
                from: session.name.clone(),
            },
            input: session.name,
        };
        PickerEffect::None
    }

    /// Bracketed paste: text goes into the active text field only; it never
    /// triggers browse commands.
    pub(crate) fn handle_paste(&mut self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return;
        }
        match &mut self.mode {
            PickerMode::Filter => {
                let previous = self.selected_name();
                self.filter.push_str(&clean);
                self.refilter(previous);
            }
            PickerMode::NameInput { input, .. } => input.push_str(&clean),
            _ => {}
        }
    }

    fn key_filter(&mut self, key: &KeyEvent) -> PickerEffect {
        let previous = self.selected_name();
        match key.code {
            KeyCode::Esc => {
                self.filter.clear();
                self.mode = PickerMode::Browse;
                self.refilter(previous);
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.filter.clear();
                self.mode = PickerMode::Browse;
                self.refilter(previous);
            }
            KeyCode::Enter => self.mode = PickerMode::Browse,
            KeyCode::Backspace => {
                self.filter.pop();
                self.refilter(previous);
            }
            KeyCode::Up => self.move_selection(false),
            KeyCode::Down => self.move_selection(true),
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.filter.push(c);
                self.refilter(previous);
            }
            _ => {}
        }
        PickerEffect::None
    }

    fn key_name_input(
        &mut self,
        key: &KeyEvent,
        purpose: NamePurpose,
        mut input: String,
    ) -> PickerEffect {
        match key.code {
            KeyCode::Esc => self.mode = PickerMode::Browse,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.mode = PickerMode::Browse;
            }
            KeyCode::Backspace => {
                input.pop();
                self.mode = PickerMode::NameInput { purpose, input };
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                input.push(c);
                self.mode = PickerMode::NameInput { purpose, input };
            }
            KeyCode::Enter => return self.submit_name(purpose, input),
            _ => {}
        }
        PickerEffect::None
    }

    fn submit_name(&mut self, purpose: NamePurpose, input: String) -> PickerEffect {
        if let NamePurpose::Rename { from } = &purpose {
            if *from == input {
                self.mode = PickerMode::Browse;
                return PickerEffect::None;
            }
        }
        if let Err(message) = validate_picker_name(&input, &self.sessions) {
            self.message = Some(PickerMessage::Error(message));
            self.mode = PickerMode::NameInput { purpose, input };
            return PickerEffect::None;
        }
        self.mode = PickerMode::Browse;
        match purpose {
            NamePurpose::New => self.attach(input),
            NamePurpose::Rename { from } => PickerEffect::Rename { from, to: input },
        }
    }

    fn key_confirm(&mut self, key: &KeyEvent, confirm: PickerConfirm) -> PickerEffect {
        match key.code {
            KeyCode::Char('y') | KeyCode::Enter => self.resolve_confirm(confirm),
            KeyCode::Char('n') | KeyCode::Esc => {
                self.mode = PickerMode::Browse;
                PickerEffect::None
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.mode = PickerMode::Browse;
                PickerEffect::None
            }
            _ => PickerEffect::None,
        }
    }

    fn resolve_confirm(&mut self, confirm: PickerConfirm) -> PickerEffect {
        self.mode = PickerMode::Browse;
        match confirm {
            PickerConfirm::Stop { name } => PickerEffect::Stop(name),
            PickerConfirm::Delete { name, running } => PickerEffect::Delete {
                name,
                stop_first: running,
            },
        }
    }

    fn key_menu(&mut self, key: &KeyEvent, x: u16, y: u16, highlighted: usize) -> PickerEffect {
        let count = MENU_ITEMS.len();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.mode = PickerMode::Menu {
                    x,
                    y,
                    highlighted: (highlighted + count - 1) % count,
                };
                PickerEffect::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.mode = PickerMode::Menu {
                    x,
                    y,
                    highlighted: (highlighted + 1) % count,
                };
                PickerEffect::None
            }
            KeyCode::Enter => self.run_menu_item(MENU_ITEMS[highlighted.min(count - 1)]),
            KeyCode::Esc | KeyCode::Char('q') => {
                self.mode = PickerMode::Browse;
                PickerEffect::None
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.mode = PickerMode::Browse;
                PickerEffect::None
            }
            _ => PickerEffect::None,
        }
    }

    fn run_menu_item(&mut self, item: PickerMenuItem) -> PickerEffect {
        self.mode = PickerMode::Browse;
        self.run_action(match item {
            PickerMenuItem::Attach => PickerAction::Activate,
            PickerMenuItem::Stop => PickerAction::Stop,
            PickerMenuItem::Delete => PickerAction::Delete,
            PickerMenuItem::Rename => PickerAction::Rename,
        })
    }

    pub(crate) fn handle_mouse(
        &mut self,
        hit: Option<PickerHit>,
        kind: MouseEventKind,
        x: u16,
        y: u16,
        at: Instant,
    ) -> PickerEffect {
        if self.mode == PickerMode::Filter
            && matches!(
                kind,
                MouseEventKind::Down(MouseButton::Left)
                    | MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
            )
        {
            self.mode = PickerMode::Browse;
        }
        let effect = match self.mode.clone() {
            PickerMode::Browse => {
                self.message = None;
                self.mouse_browse(hit, kind, x, y, at)
            }
            PickerMode::Menu { .. } => self.mouse_menu(hit, kind),
            PickerMode::Confirm(confirm) => match (kind, hit) {
                (MouseEventKind::Down(MouseButton::Left), Some(PickerHit::ConfirmYes)) => {
                    self.resolve_confirm(confirm)
                }
                (MouseEventKind::Down(MouseButton::Left), Some(PickerHit::ConfirmNo)) => {
                    self.mode = PickerMode::Browse;
                    PickerEffect::None
                }
                _ => PickerEffect::None,
            },
            PickerMode::Filter | PickerMode::NameInput { .. } => PickerEffect::None,
        };
        self.fix_scroll();
        effect
    }

    fn mouse_browse(
        &mut self,
        hit: Option<PickerHit>,
        kind: MouseEventKind,
        x: u16,
        y: u16,
        at: Instant,
    ) -> PickerEffect {
        match kind {
            MouseEventKind::ScrollUp => {
                self.selected = self.selected.saturating_sub(1);
                PickerEffect::None
            }
            MouseEventKind::ScrollDown => {
                self.selected = (self.selected + 1).min(self.row_count() - 1);
                PickerEffect::None
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let Some(PickerHit::Row(index)) = hit else {
                    self.last_click = None;
                    return PickerEffect::None;
                };
                if index >= self.row_count() {
                    return PickerEffect::None;
                }
                self.selected = index;
                let double = self.last_click.is_some_and(|(prev, t)| {
                    prev == index && at.saturating_duration_since(t) <= DOUBLE_CLICK_WINDOW
                });
                if double {
                    self.last_click = None;
                    self.run_action(PickerAction::Activate)
                } else {
                    self.last_click = Some((index, at));
                    PickerEffect::None
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                if let Some(PickerHit::Row(index)) = hit {
                    if index < self.row_count() {
                        self.selected = index;
                        if self.selected_session().is_some() {
                            self.mode = PickerMode::Menu {
                                x,
                                y,
                                highlighted: 0,
                            };
                        }
                    }
                }
                PickerEffect::None
            }
            _ => PickerEffect::None,
        }
    }

    fn mouse_menu(&mut self, hit: Option<PickerHit>, kind: MouseEventKind) -> PickerEffect {
        if !matches!(
            kind,
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right)
        ) {
            return PickerEffect::None;
        }
        match hit {
            Some(PickerHit::MenuItem(item)) => self.run_menu_item(item),
            _ => {
                self.mode = PickerMode::Browse;
                PickerEffect::None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PickerSessionStatus::{Running, Stopped};
    use super::*;

    fn sessions(names: &[(&str, PickerSessionStatus)]) -> Vec<PickerSession> {
        names
            .iter()
            .map(|(name, status)| PickerSession {
                name: (*name).to_string(),
                status: *status,
            })
            .collect()
    }

    fn n_sessions(count: usize) -> Vec<PickerSession> {
        (0..count)
            .map(|i| PickerSession {
                name: format!("s{i}"),
                status: Stopped,
            })
            .collect()
    }

    fn opts() -> PickerOptions {
        PickerOptions {
            preselect: None,
            current: None,
            inside_session: None,
            attach_allowed: true,
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ch(c: char) -> KeyEvent {
        key(KeyCode::Char(c))
    }

    fn type_str(s: &mut PickerState, text: &str) {
        for c in text.chars() {
            s.handle_key(ch(c));
        }
    }

    fn assert_visible(s: &PickerState, height: usize) {
        let rows = s.visible_rows().len();
        let vp = height.max(1);
        assert!(s.scroll() <= s.selected(), "scroll above selection");
        assert!(s.selected() < s.scroll() + vp, "selection below viewport");
        assert!(s.scroll() <= rows.saturating_sub(height));
    }

    fn row_names(s: &PickerState) -> Vec<String> {
        s.visible_rows()
            .iter()
            .map(|r| match r {
                PickerRow::Session(x) => x.name.clone(),
                PickerRow::New => "<new>".to_string(),
            })
            .collect()
    }

    #[test]
    fn selection_stays_visible_for_any_height() {
        for count in 0..=30 {
            for height in 1..=12 {
                let mut s = PickerState::new(n_sessions(count), opts());
                s.set_viewport_rows(height);
                assert_visible(&s, height);
                for _ in 0..(count + 3) {
                    s.handle_key(key(KeyCode::Down));
                    assert_visible(&s, height);
                }
                for _ in 0..(count + 3) {
                    s.handle_key(key(KeyCode::Up));
                    assert_visible(&s, height);
                }
                let smaller = 1.max(height / 2);
                s.set_viewport_rows(smaller);
                assert_visible(&s, smaller);
            }
        }
    }

    #[test]
    fn keys_map_to_actions() {
        assert_eq!(browse_action(&ch('j')), Some(PickerAction::MoveDown));
        assert_eq!(browse_action(&ch('k')), Some(PickerAction::MoveUp));
        assert_eq!(browse_action(&key(KeyCode::Up)), Some(PickerAction::MoveUp));
        assert_eq!(
            browse_action(&key(KeyCode::Down)),
            Some(PickerAction::MoveDown)
        );
        assert_eq!(
            browse_action(&key(KeyCode::Enter)),
            Some(PickerAction::Activate)
        );
        for (c, a) in [
            ('n', PickerAction::New),
            ('s', PickerAction::Stop),
            ('d', PickerAction::Delete),
            ('r', PickerAction::Rename),
            ('/', PickerAction::Filter),
            ('q', PickerAction::Quit),
        ] {
            assert_eq!(browse_action(&ch(c)), Some(a));
        }
        assert_eq!(browse_action(&key(KeyCode::Esc)), Some(PickerAction::Quit));
        assert_eq!(
            browse_action(&KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Some(PickerAction::Quit)
        );
        assert_eq!(browse_action(&ch('z')), None);
        let mut release = ch('q');
        release.kind = KeyEventKind::Release;
        assert_eq!(browse_action(&release), None);
        let mut repeat = ch('j');
        repeat.kind = KeyEventKind::Repeat;
        assert_eq!(browse_action(&repeat), Some(PickerAction::MoveDown));
    }

    #[test]
    fn movement_wraps_through_new_row() {
        let mut s = PickerState::new(n_sessions(2), opts());
        assert_eq!(s.selected(), 0);
        s.handle_key(key(KeyCode::Up));
        assert_eq!(s.selected(), 2);
        assert_eq!(s.visible_rows()[2], PickerRow::New);
        s.handle_key(key(KeyCode::Down));
        assert_eq!(s.selected(), 0);
    }

    #[test]
    fn preselect_picks_named_row() {
        let list = sessions(&[("default", Stopped), ("play", Stopped), ("work", Running)]);
        let mut o = opts();
        o.preselect = Some("work".into());
        assert_eq!(PickerState::new(list, o).selected(), 2);
    }

    #[test]
    fn missing_preselect_falls_back_to_first_row() {
        let list = sessions(&[("default", Stopped), ("play", Stopped)]);
        let mut o = opts();
        o.preselect = Some("gone".into());
        assert_eq!(PickerState::new(list, o.clone()).selected(), 0);
        let empty = PickerState::new(Vec::new(), o);
        assert_eq!(empty.selected(), 0);
        assert_eq!(empty.visible_rows(), vec![PickerRow::New]);
    }

    #[test]
    fn picker_name_validation_reuses_session_rules() {
        let s = sessions(&[("default", Stopped), ("work", Stopped)]);
        assert!(validate_picker_name("ok-1.x_y", &s).is_ok());
        assert!(validate_picker_name(".hidden", &s)
            .unwrap_err()
            .contains("start with '.'"));
        assert!(validate_picker_name("work", &s)
            .unwrap_err()
            .contains("already exists"));
        assert!(validate_picker_name("default", &s)
            .unwrap_err()
            .contains("already exists"));
        assert!(validate_picker_name(&"a".repeat(65), &s).is_err());
        assert!(validate_picker_name("a b", &s).is_err());
        assert!(validate_picker_name("", &s).is_err());
    }

    #[test]
    fn from_session_info_maps_status() {
        let info = |running, err: Option<&str>| SessionInfo {
            name: "x".into(),
            default: false,
            running,
            connection_error: err.map(str::to_string),
            socket_path: String::new(),
            session_dir: String::new(),
        };
        assert_eq!(PickerSession::from(&info(true, None)).status, Running);
        assert_eq!(PickerSession::from(&info(false, None)).status, Stopped);
        assert_eq!(
            PickerSession::from(&info(true, Some("boom"))).status,
            PickerSessionStatus::Unavailable
        );
    }

    #[test]
    fn enter_attaches_session_and_new_row_prompts() {
        let list = sessions(&[("default", Stopped), ("work", Running)]);
        let mut o = opts();
        o.preselect = Some("work".into());
        let mut s = PickerState::new(list, o);
        assert_eq!(
            s.handle_key(key(KeyCode::Enter)),
            PickerEffect::Attach("work".into())
        );

        s.handle_key(key(KeyCode::Down));
        assert_eq!(s.visible_rows()[s.selected()], PickerRow::New);
        assert_eq!(s.handle_key(key(KeyCode::Enter)), PickerEffect::None);
        assert_eq!(
            s.mode(),
            &PickerMode::NameInput {
                purpose: NamePurpose::New,
                input: String::new()
            }
        );
        type_str(&mut s, "fresh");
        assert_eq!(
            s.handle_key(key(KeyCode::Enter)),
            PickerEffect::Attach("fresh".into())
        );
    }

    #[test]
    fn empty_list_prefills_default() {
        let mut s = PickerState::new(Vec::new(), opts());
        s.handle_key(ch('n'));
        assert_eq!(
            s.mode(),
            &PickerMode::NameInput {
                purpose: NamePurpose::New,
                input: "default".into()
            }
        );
    }

    #[test]
    fn name_input_edit_validate_and_cancel() {
        let list = sessions(&[("default", Stopped), ("work", Stopped)]);
        let mut s = PickerState::new(list, opts());
        s.handle_key(ch('n'));
        type_str(&mut s, "worx");
        s.handle_key(key(KeyCode::Backspace));
        type_str(&mut s, "k");
        assert_eq!(s.handle_key(key(KeyCode::Enter)), PickerEffect::None);
        assert!(matches!(s.mode(), PickerMode::NameInput { .. }));
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Error(
                "session 'work' already exists".into()
            ))
        );
        s.handle_key(key(KeyCode::Esc));
        assert_eq!(s.mode(), &PickerMode::Browse);
    }

    #[test]
    fn attach_blocked_inside_pane_without_nested() {
        let mut o = opts();
        o.attach_allowed = false;
        let mut s = PickerState::new(sessions(&[("work", Running)]), o);
        assert_eq!(s.handle_key(key(KeyCode::Enter)), PickerEffect::None);
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Error("detach from herdr first".into()))
        );

        s.handle_key(ch('n'));
        type_str(&mut s, "fresh");
        assert_eq!(s.handle_key(key(KeyCode::Enter)), PickerEffect::None);
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Error("detach from herdr first".into()))
        );
    }

    #[test]
    fn default_session_cannot_be_deleted_or_renamed() {
        let mut s = PickerState::new(sessions(&[("default", Stopped)]), opts());
        assert_eq!(s.handle_key(ch('d')), PickerEffect::None);
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Error(
                "cannot delete the default session".into()
            ))
        );
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(s.handle_key(ch('r')), PickerEffect::None);
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Error(
                "cannot rename the default session".into()
            ))
        );
        assert_eq!(s.mode(), &PickerMode::Browse);
    }

    #[test]
    fn rename_requires_stopped_session() {
        let list = sessions(&[("x", Running), ("z", Stopped)]);
        let mut s = PickerState::new(list, opts());
        assert_eq!(s.handle_key(ch('r')), PickerEffect::None);
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Error("stop 'x' before renaming".into()))
        );
        assert_eq!(s.mode(), &PickerMode::Browse);

        let mut s = PickerState::new(sessions(&[("x", Stopped)]), opts());
        s.handle_key(ch('r'));
        assert_eq!(
            s.mode(),
            &PickerMode::NameInput {
                purpose: NamePurpose::Rename { from: "x".into() },
                input: "x".into()
            }
        );
        // unchanged name: back to browse silently
        assert_eq!(s.handle_key(key(KeyCode::Enter)), PickerEffect::None);
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(s.message(), None);

        s.handle_key(ch('r'));
        s.handle_key(key(KeyCode::Backspace));
        type_str(&mut s, "y");
        assert_eq!(
            s.handle_key(key(KeyCode::Enter)),
            PickerEffect::Rename {
                from: "x".into(),
                to: "y".into()
            }
        );
        assert_eq!(s.mode(), &PickerMode::Browse);
    }

    #[test]
    fn stop_confirms_only_for_inside_session() {
        let list = sessions(&[("work", Running), ("play", Running), ("idle", Stopped)]);
        let mut o = opts();
        o.inside_session = Some("work".into());
        let mut s = PickerState::new(list, o);
        s.handle_key(ch('s'));
        assert_eq!(
            s.mode(),
            &PickerMode::Confirm(PickerConfirm::Stop {
                name: "work".into()
            })
        );
        assert_eq!(s.handle_key(ch('y')), PickerEffect::Stop("work".into()));
        assert_eq!(s.mode(), &PickerMode::Browse);

        s.handle_key(ch('j'));
        assert_eq!(s.handle_key(ch('s')), PickerEffect::Stop("play".into()));
        assert_eq!(s.mode(), &PickerMode::Browse);

        s.handle_key(ch('j'));
        assert_eq!(s.handle_key(ch('s')), PickerEffect::None);
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Info("'idle' is not running".into()))
        );

        // New row: nothing
        s.handle_key(ch('j'));
        assert_eq!(s.handle_key(ch('s')), PickerEffect::None);
        assert_eq!(s.message(), None);
    }

    #[test]
    fn delete_confirms_and_stops_running_first() {
        let list = sessions(&[("work", Running), ("old", Stopped)]);
        let mut s = PickerState::new(list, opts());
        s.handle_key(ch('d'));
        assert_eq!(
            s.mode(),
            &PickerMode::Confirm(PickerConfirm::Delete {
                name: "work".into(),
                running: true
            })
        );
        assert_eq!(
            s.handle_key(key(KeyCode::Enter)),
            PickerEffect::Delete {
                name: "work".into(),
                stop_first: true
            }
        );
        s.handle_key(ch('j'));
        s.handle_key(ch('d'));
        assert_eq!(
            s.handle_key(ch('y')),
            PickerEffect::Delete {
                name: "old".into(),
                stop_first: false
            }
        );
        s.handle_key(ch('d'));
        assert_eq!(s.handle_key(key(KeyCode::Esc)), PickerEffect::None);
        assert_eq!(s.mode(), &PickerMode::Browse);
        s.handle_key(ch('d'));
        assert_eq!(s.handle_key(ch('n')), PickerEffect::None);
        assert_eq!(s.mode(), &PickerMode::Browse);
    }

    #[test]
    fn delete_refused_for_inside_session() {
        let mut o = opts();
        o.inside_session = Some("work".into());
        let mut s = PickerState::new(sessions(&[("work", Running), ("old", Stopped)]), o);
        assert_eq!(s.handle_key(ch('d')), PickerEffect::None);
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Error("detach from herdr first".into()))
        );
        // other sessions still deletable
        s.handle_key(ch('j'));
        s.handle_key(ch('d'));
        assert!(matches!(s.mode(), PickerMode::Confirm(_)));
    }

    #[test]
    fn menu_delete_refused_for_inside_session() {
        let mut o = opts();
        o.inside_session = Some("work".into());
        let mut s = PickerState::new(sessions(&[("work", Running)]), o);
        s.handle_mouse(
            Some(PickerHit::Row(0)),
            MouseEventKind::Down(MouseButton::Right),
            0,
            0,
            Instant::now(),
        );
        s.handle_key(ch('j'));
        s.handle_key(ch('j'));
        assert_eq!(s.handle_key(key(KeyCode::Enter)), PickerEffect::None);
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(
            s.message(),
            Some(&PickerMessage::Error("detach from herdr first".into()))
        );
    }

    #[test]
    fn paste_fills_filter_and_name_input_and_is_ignored_elsewhere() {
        let mut s = PickerState::new(sessions(&[("alpha", Stopped), ("beta", Stopped)]), opts());
        s.handle_paste("n\nd");
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(s.filter(), "");
        assert_eq!(s.visible_rows().len(), 3);

        s.handle_key(ch('/'));
        s.handle_paste("al\r\nph\x1b[a");
        assert_eq!(s.filter(), "alph[a");
        s.handle_key(key(KeyCode::Esc));

        s.handle_key(ch('n'));
        s.handle_paste("my\nname\t");
        assert_eq!(
            s.mode(),
            &PickerMode::NameInput {
                purpose: NamePurpose::New,
                input: "myname".to_string()
            }
        );
    }

    #[test]
    fn paste_in_filter_refilters() {
        let mut s = PickerState::new(sessions(&[("alpha", Stopped), ("beta", Stopped)]), opts());
        s.handle_key(ch('/'));
        s.handle_paste("bet");
        assert_eq!(row_names(&s), vec!["beta".to_string(), "<new>".into()]);
    }

    #[test]
    fn mouse_click_in_filter_mode_leaves_filter_and_selects() {
        let mut s = PickerState::new(sessions(&[("alpha", Stopped), ("alps", Stopped)]), opts());
        s.handle_key(ch('/'));
        type_str(&mut s, "al");
        let t = Instant::now();
        let left = MouseEventKind::Down(MouseButton::Left);
        s.handle_mouse(Some(PickerHit::Row(1)), left, 0, 0, t);
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(s.filter(), "al");
        assert_eq!(s.selected(), 1);
        assert_eq!(
            s.handle_mouse(
                Some(PickerHit::Row(1)),
                left,
                0,
                0,
                t + Duration::from_millis(100)
            ),
            PickerEffect::Attach("alps".into())
        );
    }

    #[test]
    fn wheel_in_filter_mode_leaves_filter() {
        let mut s = PickerState::new(sessions(&[("alpha", Stopped), ("alps", Stopped)]), opts());
        s.handle_key(ch('/'));
        s.handle_mouse(None, MouseEventKind::ScrollDown, 0, 0, Instant::now());
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(s.selected(), 1);
    }

    #[test]
    fn filter_narrows_rows_and_keeps_new_row() {
        let list = sessions(&[("default", Stopped), ("web", Stopped), ("api", Stopped)]);
        let mut s = PickerState::new(list, opts());
        s.handle_key(ch('/'));
        assert_eq!(s.mode(), &PickerMode::Filter);
        type_str(&mut s, "WE");
        assert_eq!(row_names(&s), vec!["web", "<new>"]);
        assert_eq!(s.selected(), 0);
        s.handle_key(key(KeyCode::Esc));
        assert_eq!(s.filter(), "");
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(row_names(&s), vec!["default", "web", "api", "<new>"]);
        assert_eq!(
            s.visible_rows()[s.selected()],
            PickerRow::Session(&PickerSession {
                name: "web".into(),
                status: Stopped
            })
        );
    }

    #[test]
    fn filter_enter_keeps_filter() {
        let list = sessions(&[("default", Stopped), ("web", Stopped)]);
        let mut s = PickerState::new(list, opts());
        s.handle_key(ch('/'));
        type_str(&mut s, "we");
        s.handle_key(key(KeyCode::Enter));
        assert_eq!(s.mode(), &PickerMode::Browse);
        assert_eq!(s.filter(), "we");
        assert_eq!(row_names(&s), vec!["web", "<new>"]);
    }

    #[test]
    fn filter_without_match_selects_new_row_and_prefills_name() {
        let list = sessions(&[("default", Stopped), ("web", Stopped)]);
        let mut s = PickerState::new(list, opts());
        s.handle_key(ch('/'));
        type_str(&mut s, "zzz");
        s.handle_key(key(KeyCode::Enter));
        assert_eq!(s.visible_rows(), vec![PickerRow::New]);
        assert_eq!(s.visible_rows()[s.selected()], PickerRow::New);
        assert_eq!(s.handle_key(key(KeyCode::Enter)), PickerEffect::None);
        assert_eq!(
            s.mode(),
            &PickerMode::NameInput {
                purpose: NamePurpose::New,
                input: "zzz".into()
            }
        );
    }

    #[test]
    fn replace_sessions_keeps_selection_by_name() {
        let mut s = PickerState::new(
            sessions(&[("a", Stopped), ("work", Stopped), ("c", Stopped)]),
            opts(),
        );
        s.select_name("work");
        assert_eq!(s.selected(), 1);
        s.replace_sessions(sessions(&[
            ("x", Stopped),
            ("y", Stopped),
            ("work", Running),
        ]));
        assert_eq!(s.selected(), 2);
        // removed: clamped in range
        s.replace_sessions(sessions(&[("x", Stopped)]));
        assert!(s.selected() < s.visible_rows().len());
        // clamped onto the New row; New stays New on later reloads
        assert_eq!(s.visible_rows()[s.selected()], PickerRow::New);
        s.replace_sessions(sessions(&[("x", Stopped), ("y", Stopped)]));
        assert_eq!(s.visible_rows()[s.selected()], PickerRow::New);
        assert!(!s.select_name("nope"));
    }

    #[test]
    fn double_click_attaches_and_wheel_moves() {
        let list = sessions(&[("a", Stopped), ("b", Stopped), ("c", Stopped)]);
        let mut s = PickerState::new(list, opts());
        let t = Instant::now();
        let left = MouseEventKind::Down(MouseButton::Left);
        assert_eq!(
            s.handle_mouse(Some(PickerHit::Row(1)), left, 0, 0, t),
            PickerEffect::None
        );
        assert_eq!(s.selected(), 1);
        assert_eq!(
            s.handle_mouse(
                Some(PickerHit::Row(1)),
                left,
                0,
                0,
                t + Duration::from_millis(200)
            ),
            PickerEffect::Attach("b".into())
        );
        // too slow: selection only
        s.handle_mouse(
            Some(PickerHit::Row(2)),
            left,
            0,
            0,
            t + Duration::from_secs(1),
        );
        assert_eq!(
            s.handle_mouse(
                Some(PickerHit::Row(2)),
                left,
                0,
                0,
                t + Duration::from_millis(1500)
            ),
            PickerEffect::None
        );
        assert_eq!(s.selected(), 2);
        // wheel
        s.handle_mouse(None, MouseEventKind::ScrollUp, 0, 0, t);
        assert_eq!(s.selected(), 1);
        s.handle_mouse(None, MouseEventKind::ScrollDown, 0, 0, t);
        s.handle_mouse(None, MouseEventKind::ScrollDown, 0, 0, t);
        assert_eq!(s.selected(), 3);
        s.handle_mouse(None, MouseEventKind::ScrollDown, 0, 0, t);
        assert_eq!(s.selected(), 3, "wheel does not wrap");
        s.set_viewport_rows(1);
        for _ in 0..5 {
            s.handle_mouse(None, MouseEventKind::ScrollUp, 0, 0, t);
        }
        assert_eq!(s.selected(), 0);
        assert_visible(&s, 1);
    }

    #[test]
    fn right_click_opens_menu_with_same_actions() {
        let list = sessions(&[("a", Stopped), ("b", Stopped)]);
        let mut s = PickerState::new(list, opts());
        let t = Instant::now();
        let right = MouseEventKind::Down(MouseButton::Right);
        let left = MouseEventKind::Down(MouseButton::Left);
        s.handle_mouse(Some(PickerHit::Row(1)), right, 5, 6, t);
        assert_eq!(s.selected(), 1);
        assert_eq!(
            s.mode(),
            &PickerMode::Menu {
                x: 5,
                y: 6,
                highlighted: 0
            }
        );
        assert_eq!(
            s.handle_mouse(
                Some(PickerHit::MenuItem(PickerMenuItem::Delete)),
                left,
                0,
                0,
                t
            ),
            PickerEffect::None
        );
        assert_eq!(
            s.mode(),
            &PickerMode::Confirm(PickerConfirm::Delete {
                name: "b".into(),
                running: false
            })
        );
        s.handle_mouse(Some(PickerHit::ConfirmNo), left, 0, 0, t);
        assert_eq!(s.mode(), &PickerMode::Browse);

        s.handle_mouse(Some(PickerHit::Row(0)), right, 1, 1, t);
        assert_eq!(
            s.handle_mouse(
                Some(PickerHit::MenuItem(PickerMenuItem::Attach)),
                left,
                0,
                0,
                t
            ),
            PickerEffect::Attach("a".into())
        );

        s.handle_mouse(Some(PickerHit::Row(0)), right, 1, 1, t);
        s.handle_mouse(None, left, 0, 0, t);
        assert_eq!(s.mode(), &PickerMode::Browse);

        // right click on New row: no menu
        s.handle_mouse(Some(PickerHit::Row(2)), right, 1, 1, t);
        assert_eq!(s.mode(), &PickerMode::Browse);
    }

    #[test]
    fn menu_keys_navigate_and_run() {
        let list = sessions(&[("a", Stopped)]);
        let mut s = PickerState::new(list, opts());
        let t = Instant::now();
        s.handle_mouse(
            Some(PickerHit::Row(0)),
            MouseEventKind::Down(MouseButton::Right),
            2,
            3,
            t,
        );
        s.handle_key(key(KeyCode::Down));
        s.handle_key(key(KeyCode::Down));
        s.handle_key(key(KeyCode::Down));
        assert_eq!(
            s.mode(),
            &PickerMode::Menu {
                x: 2,
                y: 3,
                highlighted: 3
            }
        );
        s.handle_key(key(KeyCode::Down));
        assert_eq!(
            s.mode(),
            &PickerMode::Menu {
                x: 2,
                y: 3,
                highlighted: 0
            }
        );
        s.handle_key(key(KeyCode::Up));
        assert_eq!(s.handle_key(key(KeyCode::Enter)), PickerEffect::None);
        assert!(matches!(
            s.mode(),
            PickerMode::NameInput {
                purpose: NamePurpose::Rename { .. },
                ..
            }
        ));
        s.handle_key(key(KeyCode::Esc));
        s.handle_mouse(
            Some(PickerHit::Row(0)),
            MouseEventKind::Down(MouseButton::Right),
            2,
            3,
            t,
        );
        s.handle_key(key(KeyCode::Esc));
        assert_eq!(s.mode(), &PickerMode::Browse);
    }

    #[test]
    fn browse_input_clears_previous_message() {
        let mut s = PickerState::new(sessions(&[("default", Stopped)]), opts());
        s.handle_key(ch('d'));
        assert!(s.message().is_some());
        s.handle_key(ch('z'));
        assert_eq!(s.message(), None);
        s.handle_key(ch('d'));
        s.handle_mouse(None, MouseEventKind::Moved, 0, 0, Instant::now());
        assert_eq!(s.message(), None);
    }

    #[test]
    fn quit_actions() {
        let mut s = PickerState::new(Vec::new(), opts());
        assert_eq!(s.handle_key(ch('q')), PickerEffect::Quit);
        assert_eq!(s.handle_key(key(KeyCode::Esc)), PickerEffect::Quit);
    }
}
