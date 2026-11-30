//! Full-screen rendering and hit-testing for the launch session picker.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};

use super::model::{
    NamePurpose, PickerConfirm, PickerHit, PickerMenuItem, PickerMessage, PickerMode, PickerRow,
    PickerSessionStatus, PickerState,
};
use crate::app::state::Palette;
use crate::client::shell::{button, display_width, panel, popup, put_right_text, put_text, row};

const MAX_PANEL_WIDTH: u16 = 72;
const FOOTER_HINTS: &str = " ↑↓ move  ↵ attach  n new  s stop  d del  r rename  / filter  q quit";
const CURRENT_MARKER: &str = " (current)";
const MENU_LABELS: [(PickerMenuItem, &str); 4] = [
    (PickerMenuItem::Attach, "Attach"),
    (PickerMenuItem::Stop, "Stop"),
    (PickerMenuItem::Delete, "Delete"),
    (PickerMenuItem::Rename, "Rename"),
];

#[derive(Debug, Clone, Copy)]
pub(crate) struct PickerGeometry {
    pub panel: Rect,
    pub search: Rect,
    pub list: Rect,
    pub message: Rect,
    pub footer: Rect,
}

/// `None` when the area cannot hold the panel plus at least one list row.
pub(crate) fn picker_geometry(area: Rect) -> Option<PickerGeometry> {
    let width = area.width.saturating_sub(4).min(MAX_PANEL_WIDTH);
    let height = area.height.saturating_sub(2);
    if width < 4 {
        return None;
    }
    let panel = Rect::new(
        area.x.saturating_add(area.width.saturating_sub(width) / 2),
        area.y
            .saturating_add(area.height.saturating_sub(height) / 2),
        width,
        height,
    );
    // Inner rows: search, separator, list, message, footer.
    let inner = Rect::new(
        panel.x.saturating_add(1),
        panel.y.saturating_add(1),
        panel.width.saturating_sub(2),
        panel.height.saturating_sub(2),
    );
    let list_height = inner.height.checked_sub(4).filter(|h| *h >= 1)?;
    let list_y = inner.y.saturating_add(2);
    Some(PickerGeometry {
        panel,
        search: Rect::new(inner.x, inner.y, inner.width, 1),
        list: Rect::new(inner.x, list_y, inner.width, list_height),
        message: Rect::new(inner.x, list_y.saturating_add(list_height), inner.width, 1),
        footer: Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1),
    })
}

pub(crate) fn list_viewport_rows(area: Rect) -> usize {
    picker_geometry(area).map_or(1, |g| g.list.height as usize)
}

#[derive(Debug, Default)]
pub(crate) struct PickerHits {
    pub rows: Vec<(Rect, usize)>,
    pub menu: Vec<(Rect, PickerMenuItem)>,
    pub confirm_yes: Rect,
    pub confirm_no: Rect,
}

fn contains(rect: Rect, x: u16, y: u16) -> bool {
    rect.contains(Position::new(x, y))
}

/// Menu and confirm buttons sit above the list, so they win over rows.
pub(crate) fn hit_test(hits: &PickerHits, x: u16, y: u16) -> Option<PickerHit> {
    if let Some((_, item)) = hits.menu.iter().find(|(r, _)| contains(*r, x, y)) {
        return Some(PickerHit::MenuItem(*item));
    }
    if contains(hits.confirm_yes, x, y) {
        return Some(PickerHit::ConfirmYes);
    }
    if contains(hits.confirm_no, x, y) {
        return Some(PickerHit::ConfirmNo);
    }
    hits.rows
        .iter()
        .find(|(r, _)| contains(*r, x, y))
        .map(|(_, i)| PickerHit::Row(*i))
}

pub(crate) fn render_picker(buf: &mut Buffer, state: &PickerState, p: &Palette) -> PickerHits {
    let mut hits = PickerHits::default();
    let area = buf.area;
    let Some(geo) = picker_geometry(area) else {
        put_text(
            buf,
            area.x,
            area.y,
            area.width,
            "terminal too small",
            Style::default(),
        );
        return hits;
    };
    if panel(buf, geo.panel, p.accent, p.panel_bg).is_none() {
        return hits;
    }
    let hint = Style::default().fg(p.overlay0).bg(p.panel_bg);

    put_text(
        buf,
        geo.panel.x.saturating_add(2),
        geo.panel.y,
        geo.panel.width.saturating_sub(4),
        " Sessions ",
        Style::default().fg(p.accent).bg(p.panel_bg),
    );

    render_search(buf, state, &geo, p);

    for x in geo.search.x..geo.search.right() {
        if let Some(cell) = buf.cell_mut((x, geo.search.y.saturating_add(1))) {
            cell.set_symbol("─")
                .set_style(Style::default().fg(p.surface1).bg(p.panel_bg));
        }
    }

    render_list(buf, state, &geo, p, &mut hits);

    if let Some(message) = state.message() {
        let (text, color) = match message {
            PickerMessage::Error(t) => (t, p.red),
            PickerMessage::Info(t) => (t, p.green),
        };
        put_text(
            buf,
            geo.message.x,
            geo.message.y,
            geo.message.width,
            &format!(" {text}"),
            Style::default().fg(color).bg(p.panel_bg),
        );
    }
    put_text(
        buf,
        geo.footer.x,
        geo.footer.y,
        geo.footer.width,
        FOOTER_HINTS,
        hint,
    );

    match state.mode() {
        PickerMode::NameInput { purpose, input } => render_name_input(buf, purpose, input, p),
        PickerMode::Confirm(confirm) => render_confirm(buf, confirm, p, &mut hits),
        PickerMode::Menu { x, y, highlighted } => {
            render_menu(buf, *x, *y, *highlighted, p, &mut hits)
        }
        PickerMode::Browse | PickerMode::Filter => {}
    }
    hits
}

fn render_search(buf: &mut Buffer, state: &PickerState, geo: &PickerGeometry, p: &Palette) {
    let focused = matches!(state.mode(), PickerMode::Filter);
    let count = state.visible_rows().len().saturating_sub(1);
    let count_text = format!(
        "{count} {} ",
        if count == 1 { "session" } else { "sessions" }
    );
    let count_width = display_width(&count_text).min(geo.search.width);
    let (text, style) = if state.filter().is_empty() && !focused {
        (
            " / filter by name".to_string(),
            Style::default().fg(p.overlay0).bg(p.panel_bg),
        )
    } else {
        (
            format!(" / {}", state.filter()),
            Style::default().fg(p.text).bg(p.panel_bg),
        )
    };
    put_text(
        buf,
        geo.search.x,
        geo.search.y,
        geo.search
            .width
            .saturating_sub(count_width.saturating_add(1)),
        &text,
        style,
    );
    put_right_text(
        buf,
        geo.search,
        geo.search.y,
        &count_text,
        Style::default().fg(p.overlay0).bg(p.panel_bg),
    );
}

fn render_list(
    buf: &mut Buffer,
    state: &PickerState,
    geo: &PickerGeometry,
    p: &Palette,
    hits: &mut PickerHits,
) {
    let rows = state.visible_rows();
    let viewport = geo.list.height as usize;
    let overflow = rows.len() > viewport;
    let content_width = geo.list.width.saturating_sub(u16::from(overflow));
    for (offset, (index, row_kind)) in rows
        .iter()
        .enumerate()
        .skip(state.scroll())
        .take(viewport)
        .enumerate()
    {
        let rect = Rect::new(
            geo.list.x,
            geo.list.y.saturating_add(offset as u16),
            content_width,
            1,
        );
        let selected = index == state.selected();
        let base = if selected {
            Style::default()
                .fg(p.accent_foreground())
                .bg(p.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(p.text).bg(p.panel_bg)
        };
        buf.set_style(rect, base);
        match row_kind {
            PickerRow::New => {
                let style = if selected {
                    base
                } else {
                    Style::default().fg(p.teal).bg(p.panel_bg)
                };
                put_text(buf, rect.x, rect.y, rect.width, " + New session", style);
            }
            PickerRow::Session(session) => {
                let (label, color) = match session.status {
                    PickerSessionStatus::Running => ("running", p.green),
                    PickerSessionStatus::Stopped => ("stopped", p.overlay0),
                    PickerSessionStatus::Unavailable => ("unavailable", p.peach),
                };
                let status_style = if selected {
                    base
                } else {
                    Style::default().fg(color).bg(p.panel_bg)
                };
                let status_width = display_width(label).min(rect.width);
                put_text(
                    buf,
                    rect.right().saturating_sub(status_width.saturating_add(1)),
                    rect.y,
                    status_width,
                    label,
                    status_style,
                );
                let avail = (rect.width as usize)
                    .saturating_sub(status_width as usize)
                    .saturating_sub(2);
                let name = crate::ui::truncate_end(&format!(" {}", session.name), avail);
                let name_width = display_width(&name);
                put_text(buf, rect.x, rect.y, name_width, &name, base);
                if state.current() == Some(session.name.as_str()) {
                    let marker_width = display_width(CURRENT_MARKER);
                    if name_width as usize + marker_width as usize <= avail {
                        let style = if selected {
                            base
                        } else {
                            Style::default().fg(p.subtext0).bg(p.panel_bg)
                        };
                        put_text(
                            buf,
                            rect.x.saturating_add(name_width),
                            rect.y,
                            marker_width,
                            CURRENT_MARKER,
                            style,
                        );
                    }
                }
            }
        }
        hits.rows.push((rect, index));
    }
    if overflow {
        let track = Rect::new(
            geo.list.right().saturating_sub(1),
            geo.list.y,
            1,
            geo.list.height,
        );
        let max = rows.len().saturating_sub(viewport);
        crate::ui::render_scrollbar_buffer(
            buf,
            crate::pane::ScrollMetrics {
                offset_from_bottom: max.saturating_sub(state.scroll()),
                max_offset_from_bottom: max,
                viewport_rows: viewport,
            },
            track,
            p.overlay0,
            p.overlay1,
            "▐",
        );
    }
}

fn render_name_input(buf: &mut Buffer, purpose: &NamePurpose, input: &str, p: &Palette) {
    let Some(q) = popup(buf.area, 56, 7) else {
        return;
    };
    let Some(i) = panel(buf, q, p.accent, p.panel_bg) else {
        return;
    };
    let title = match purpose {
        NamePurpose::New => "New session".to_string(),
        NamePurpose::Rename { from } => format!("Rename '{from}'"),
    };
    put_text(
        buf,
        i.x,
        i.y,
        i.width,
        &format!(" {title}"),
        Style::default()
            .fg(p.text)
            .bg(p.panel_bg)
            .add_modifier(Modifier::BOLD),
    );
    let field = Rect::new(i.x, i.y.saturating_add(2), i.width, 1);
    let field_style = Style::default().fg(p.text).bg(p.surface0);
    buf.set_style(field, field_style);
    let text_width = field.width.saturating_sub(2);
    // Keep the caret visible: show the tail when the input is too long.
    let shown = tail_fitting(input, text_width.saturating_sub(1) as usize);
    put_text(
        buf,
        field.x.saturating_add(1),
        field.y,
        text_width,
        shown,
        field_style,
    );
    let caret_x = field
        .x
        .saturating_add(1)
        .saturating_add(display_width(shown));
    if caret_x < field.right() {
        if let Some(cell) = buf.cell_mut((caret_x, field.y)) {
            cell.set_style(field_style.add_modifier(Modifier::REVERSED));
        }
    }
    let rs = row(i, &[8, 12], 2, 3);
    let [save, cancel] = rs.as_slice() else {
        return;
    };
    button(
        buf,
        *save,
        " ↵ save ",
        Style::default()
            .fg(p.accent_foreground())
            .bg(p.accent)
            .add_modifier(Modifier::BOLD),
    );
    button(
        buf,
        *cancel,
        " esc cancel ",
        Style::default()
            .fg(p.text)
            .bg(p.surface0)
            .add_modifier(Modifier::BOLD),
    );
}

fn tail_fitting(text: &str, max_width: usize) -> &str {
    let mut start = text.len();
    let mut width = 0;
    for (idx, ch) in text.char_indices().rev() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + w > max_width {
            break;
        }
        width += w;
        start = idx;
    }
    &text[start..]
}

fn render_confirm(buf: &mut Buffer, confirm: &PickerConfirm, p: &Palette, hits: &mut PickerHits) {
    let Some(q) = popup(buf.area, 64, 6) else {
        return;
    };
    let Some(i) = panel(buf, q, p.red, p.panel_bg) else {
        return;
    };
    let (title, detail) = match confirm {
        PickerConfirm::Stop { name } => (format!("Stop '{name}'?"), "You are inside this session."),
        PickerConfirm::Delete { name, running } => (
            format!("Delete '{name}'?"),
            if *running {
                "It is running and will be stopped first."
            } else {
                "This removes its saved state."
            },
        ),
    };
    put_text(
        buf,
        i.x,
        i.y,
        i.width,
        &format!(" {title}"),
        Style::default()
            .fg(p.red)
            .bg(p.panel_bg)
            .add_modifier(Modifier::BOLD),
    );
    put_text(
        buf,
        i.x,
        i.y.saturating_add(1),
        i.width,
        &format!(" {detail}"),
        Style::default().fg(p.text).bg(p.panel_bg),
    );
    let rs = row(i, &[13, 12], 2, 3);
    let [ok, cancel] = rs.as_slice() else {
        return;
    };
    button(
        buf,
        *ok,
        " ↵ confirm ",
        Style::default()
            .fg(p.fill_foreground())
            .bg(p.red)
            .add_modifier(Modifier::BOLD),
    );
    button(
        buf,
        *cancel,
        " esc cancel ",
        Style::default()
            .fg(p.text)
            .bg(p.surface0)
            .add_modifier(Modifier::BOLD),
    );
    hits.confirm_yes = *ok;
    hits.confirm_no = *cancel;
}

fn render_menu(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    highlighted: usize,
    p: &Palette,
    hits: &mut PickerHits,
) {
    let screen = buf.area;
    let max_label = MENU_LABELS
        .iter()
        .map(|(_, l)| display_width(l))
        .max()
        .unwrap_or(0);
    let width = max_label.saturating_add(4).max(14).min(screen.width.max(1));
    let height = (MENU_LABELS.len() as u16)
        .saturating_add(2)
        .min(screen.height.max(1));
    let x = x.min(screen.x.saturating_add(screen.width.saturating_sub(width)));
    let y = y.min(
        screen
            .y
            .saturating_add(screen.height.saturating_sub(height)),
    );
    let Some(inner) = panel(buf, Rect::new(x, y, width, height), p.accent, p.panel_bg) else {
        return;
    };
    for (index, (item, label)) in MENU_LABELS.iter().enumerate() {
        let row_y = inner.y.saturating_add(index as u16);
        if row_y >= inner.bottom() {
            break;
        }
        let rect = Rect::new(inner.x, row_y, inner.width, 1);
        let style = if index == highlighted {
            Style::default()
                .fg(p.accent_foreground())
                .bg(p.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(p.text).bg(p.panel_bg)
        };
        buf.set_style(rect, style);
        put_text(buf, rect.x, rect.y, rect.width, &format!(" {label}"), style);
        hits.menu.push((rect, *item));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::Palette;
    use crate::client::session_picker::model::{
        NamePurpose, PickerConfirm, PickerMode, PickerOptions, PickerSession, PickerSessionStatus,
    };
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn session(name: &str, status: PickerSessionStatus) -> PickerSession {
        PickerSession {
            name: name.to_string(),
            status,
        }
    }

    fn options(preselect: Option<&str>) -> PickerOptions {
        PickerOptions {
            preselect: preselect.map(str::to_string),
            current: preselect.map(str::to_string),
            inside_session: None,
            attach_allowed: true,
        }
    }

    fn two_sessions() -> PickerState {
        PickerState::new(
            vec![
                session("default", PickerSessionStatus::Stopped),
                session("work", PickerSessionStatus::Running),
            ],
            options(None),
        )
    }

    fn line(buf: &Buffer, y: u16) -> String {
        (buf.area.x..buf.area.right())
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect()
    }

    fn all_text(buf: &Buffer) -> String {
        (buf.area.y..buf.area.bottom())
            .map(|y| line(buf, y))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn row_text_containing(buf: &Buffer, needle: &str) -> String {
        (buf.area.y..buf.area.bottom())
            .map(|y| line(buf, y))
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no row containing {needle:?}"))
    }

    fn render_at(w: u16, h: u16) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        render_picker(&mut buf, &two_sessions(), &Palette::catppuccin());
        buf
    }

    #[test]
    fn render_shows_title_rows_status_and_new_row() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
        let hits = render_picker(&mut buf, &two_sessions(), &Palette::catppuccin());
        assert!(all_text(&buf).contains("Sessions"));
        assert!(row_text_containing(&buf, "work").contains("running"));
        assert!(row_text_containing(&buf, "default").contains("stopped"));
        assert!(all_text(&buf).contains("+ New session"));
        assert!(all_text(&buf).contains("↵ attach"));
        assert_eq!(hits.rows.len(), 3);
    }

    #[test]
    fn current_marker_follows_preselect() {
        let state = PickerState::new(
            vec![
                session("default", PickerSessionStatus::Stopped),
                session("work", PickerSessionStatus::Running),
            ],
            options(Some("work")),
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
        render_picker(&mut buf, &state, &Palette::catppuccin());
        assert!(row_text_containing(&buf, "work").contains("(current)"));
        assert!(!row_text_containing(&buf, "default").contains("(current)"));
    }

    #[test]
    fn current_marker_absent_without_current_session() {
        let mut o = options(Some("default"));
        o.current = None;
        let state = PickerState::new(vec![session("default", PickerSessionStatus::Stopped)], o);
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
        render_picker(&mut buf, &state, &Palette::catppuccin());
        assert!(!all_text(&buf).contains("(current)"));
    }

    #[test]
    fn footer_fits_at_wide_terminal() {
        let state = two_sessions();
        let mut buf = Buffer::empty(Rect::new(0, 0, 120, 40));
        render_picker(&mut buf, &state, &Palette::catppuccin());
        let text = all_text(&buf);
        assert!(text.contains("q quit"), "{text}");
        assert!(text.contains("/ filter"), "{text}");
        assert!(display_width(FOOTER_HINTS) as usize <= 70);
    }

    #[test]
    fn selected_row_is_rendered_after_scrolling() {
        let sessions = (0..40)
            .map(|i| session(&format!("s{i:02}"), PickerSessionStatus::Stopped))
            .collect();
        let mut state = PickerState::new(sessions, options(None));
        let area = Rect::new(0, 0, 60, 10);
        state.set_viewport_rows(list_viewport_rows(area));
        for _ in 0..35 {
            state.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        let mut buf = Buffer::empty(area);
        let hits = render_picker(&mut buf, &state, &Palette::catppuccin());
        assert!(all_text(&buf).contains("s35"));
        assert!(hits.rows.iter().any(|(_, i)| *i == state.selected()));
        assert!(all_text(&buf).contains("▐"));
    }

    #[test]
    fn render_survives_tiny_and_zero_areas() {
        let state = two_sessions();
        let p = Palette::catppuccin();
        for (w, h) in [(0, 0), (1, 1), (20, 5), (23, 6), (24, 7), (200, 3)] {
            render_picker(&mut Buffer::empty(Rect::new(0, 0, w, h)), &state, &p);
        }
        assert!(all_text(&render_at(20, 5)).contains("terminal too small"));
        assert!(picker_geometry(Rect::new(0, 0, 20, 5)).is_none());
        assert!(picker_geometry(Rect::new(0, 0, 0, 0)).is_none());
    }

    #[test]
    fn long_name_truncates_but_status_stays_visible() {
        let state = PickerState::new(
            vec![session(&"a".repeat(64), PickerSessionStatus::Running)],
            options(None),
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 12));
        render_picker(&mut buf, &state, &Palette::catppuccin());
        let r = row_text_containing(&buf, "aaaa");
        assert!(r.contains("running"));
        assert!(r.contains('…'));
    }

    #[test]
    fn hit_test_maps_rows_and_prefers_overlay() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
        let hits = render_picker(&mut buf, &two_sessions(), &Palette::catppuccin());
        let r = hits.rows[1].0;
        assert_eq!(hit_test(&hits, r.x + 1, r.y), Some(PickerHit::Row(1)));
        assert_eq!(hit_test(&hits, 0, 0), None);

        let mut confirm = two_sessions();
        confirm.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        confirm.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert!(matches!(
            confirm.mode(),
            PickerMode::Confirm(PickerConfirm::Delete { .. })
        ));
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
        let hits = render_picker(&mut buf, &confirm, &Palette::catppuccin());
        assert!(all_text(&buf).contains("Delete 'work'?"));
        assert!(all_text(&buf).contains("It is running and will be stopped first."));
        let y = hits.confirm_yes;
        assert_eq!(hit_test(&hits, y.x, y.y), Some(PickerHit::ConfirmYes));
        let n = hits.confirm_no;
        assert_eq!(hit_test(&hits, n.x, n.y), Some(PickerHit::ConfirmNo));
    }

    #[test]
    fn menu_overlay_lists_items_and_hits() {
        let mut state = two_sessions();
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
        let probe = render_picker(&mut buf, &state, &Palette::catppuccin());
        let hit_row = probe.rows[1].0;
        let _ = state.handle_mouse(
            Some(PickerHit::Row(1)),
            crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Right),
            hit_row.x + 2,
            hit_row.y,
            std::time::Instant::now(),
        );
        assert!(matches!(state.mode(), PickerMode::Menu { .. }));
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
        let hits = render_picker(&mut buf, &state, &Palette::catppuccin());
        assert_eq!(hits.menu.len(), 4);
        for label in ["Attach", "Stop", "Delete", "Rename"] {
            assert!(all_text(&buf).contains(label), "{label}");
        }
        let (r, item) = hits.menu[2];
        assert_eq!(hit_test(&hits, r.x, r.y), Some(PickerHit::MenuItem(item)));
    }

    #[test]
    fn name_input_overlay_shows_title_and_buttons() {
        let mut state = two_sessions();
        state.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert!(matches!(
            state.mode(),
            PickerMode::NameInput {
                purpose: NamePurpose::New,
                ..
            }
        ));
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
        render_picker(&mut buf, &state, &Palette::catppuccin());
        let t = all_text(&buf);
        assert!(t.contains("New session"));
        assert!(t.contains("↵ save"));
        assert!(t.contains("esc cancel"));
    }

    #[test]
    fn list_viewport_matches_geometry() {
        let area = Rect::new(0, 0, 80, 20);
        assert_eq!(
            list_viewport_rows(area),
            picker_geometry(area).unwrap().list.height as usize
        );
        assert_eq!(list_viewport_rows(Rect::new(0, 0, 5, 3)), 1);
    }
}
