//! Draws the files toggle, panel and viewer from cached state. No IO here.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::file_viewer::render_viewer;
use super::files_panel::{
    relative_path, FileRowKind, FilesFocus, FilesHits, FilesPanel, FILES_HEADER_ROWS,
    SEARCH_FILE_CAP,
};
use super::mirror::{render_edge_moved, Shift};
use super::render::put_text;
use super::state::ClientShellLayout;
use crate::app::state::Palette;

pub(super) fn render_files_columns(
    buffer: &mut Buffer,
    layout: &ClientShellLayout,
    files: &mut FilesPanel,
    local: bool,
    mirrored: bool,
    palette: &Palette,
) {
    files.hits = FilesHits::default();
    if !layout.files_toggle.is_empty() {
        files.hits.toggle = layout.files_toggle;
        let style = if files.open {
            Style::default()
                .fg(palette.accent_foreground())
                .bg(palette.accent)
        } else {
            Style::default().fg(palette.overlay1).bg(palette.panel_bg)
        };
        put_text(
            buffer,
            layout.files_toggle.x,
            layout.files_toggle.y,
            layout.files_toggle.width,
            " files ",
            style,
        );
    }
    if !files.open || layout.files_panel.is_empty() {
        return;
    }
    if !layout.file_viewer.is_empty() {
        let title = files
            .viewer
            .as_ref()
            .map(|viewer| relative_path(files.root_path(), &viewer.path))
            .unwrap_or_default();
        let focused = files.focus == Some(FilesFocus::Viewer);
        if let Some(viewer) = files.viewer.as_mut() {
            // Mirrored, the viewer's separator faces the panes on its right.
            let shift = if mirrored { Shift::Left } else { Shift::None };
            let rendered = render_edge_moved(buffer, layout.file_viewer, shift, |buffer, area| {
                render_viewer(buffer, area, viewer, &title, focused, palette)
            });
            files.hits.viewer = layout.file_viewer;
            let viewer = layout.file_viewer;
            let border_x = if mirrored {
                viewer.right().saturating_sub(1)
            } else {
                viewer.x
            };
            files.hits.viewer_border = Rect::new(border_x, viewer.y, 1, viewer.height);
            files.hits.viewer_close = rendered.close;
            files.hits.viewer_body = rendered.body;
        }
    }
    render_panel(buffer, layout.files_panel, files, local, mirrored, palette);
}

fn render_panel(
    buffer: &mut Buffer,
    area: Rect,
    files: &mut FilesPanel,
    local: bool,
    mirrored: bool,
    palette: &Palette,
) {
    let base = Style::default().fg(palette.text).bg(palette.sidebar_bg);
    buffer.set_style(area, base);
    files.hits.panel = area;
    // The border faces the panes: left normally, right when mirrored.
    let border_x = if mirrored {
        area.right().saturating_sub(1)
    } else {
        area.x
    };
    files.hits.border = Rect::new(border_x, area.y, 1, area.height);
    for y in area.y..area.bottom() {
        put_text(
            buffer,
            border_x,
            y,
            1,
            "│",
            Style::default()
                .fg(palette.surface_dim)
                .bg(palette.sidebar_bg),
        );
    }
    let inner = Rect::new(
        area.x.saturating_add(u16::from(!mirrored)),
        area.y,
        area.width.saturating_sub(1),
        area.height,
    );
    if inner.width < 4 || inner.height == 0 {
        return;
    }
    let focused = files.focus.is_some();
    files.hits.close = Rect::new(inner.right().saturating_sub(3), inner.y, 3, 1);
    let root_name = files
        .root_path()
        .and_then(|root| root.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    put_text(
        buffer,
        inner.x,
        inner.y,
        inner.width.saturating_sub(3),
        " Files",
        base.fg(if focused {
            palette.accent
        } else {
            palette.overlay1
        })
        .add_modifier(Modifier::BOLD),
    );
    put_text(
        buffer,
        inner.x + 7,
        inner.y,
        inner.width.saturating_sub(10),
        &root_name,
        base.fg(palette.overlay0),
    );
    put_text(
        buffer,
        files.hits.close.x,
        inner.y,
        3,
        " × ",
        base.fg(palette.overlay1),
    );
    if inner.height < FILES_HEADER_ROWS + 1 {
        return;
    }
    let body = Rect::new(
        inner.x,
        inner.y + FILES_HEADER_ROWS,
        inner.width,
        inner.height - FILES_HEADER_ROWS,
    );
    if !local {
        put_text(
            buffer,
            body.x + 1,
            body.y,
            body.width.saturating_sub(1),
            "files are local only",
            base.fg(palette.overlay0),
        );
        return;
    }
    render_search_row(
        buffer,
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
        files,
        palette,
    );
    files.hits.body = body;
    if files.root.is_none() {
        put_text(
            buffer,
            body.x + 1,
            body.y,
            body.width.saturating_sub(1),
            "no folder for this space",
            base.fg(palette.overlay0),
        );
        return;
    }
    if files.search.active() {
        render_search_results(buffer, body, files, palette);
    } else {
        render_tree(buffer, body, files, palette);
    }
}

fn render_search_row(buffer: &mut Buffer, row: Rect, files: &mut FilesPanel, palette: &Palette) {
    files.hits.search = row;
    let editing = files.focus == Some(FilesFocus::Search);
    let base = Style::default().bg(palette.sidebar_bg);
    put_text(
        buffer,
        row.x,
        row.y,
        2,
        " /",
        base.fg(if editing || files.search.active() {
            palette.accent
        } else {
            palette.overlay0
        }),
    );
    let field = Rect::new(row.x + 3, row.y, row.width.saturating_sub(4), 1);
    if !editing && !files.search.active() {
        put_text(
            buffer,
            field.x,
            field.y,
            field.width,
            "search files",
            base.fg(palette.overlay0),
        );
        return;
    }
    let (text, cursor) = files.search.query.viewport(field.width);
    put_text(
        buffer,
        field.x,
        field.y,
        field.width,
        text,
        base.fg(palette.text),
    );
    if editing && cursor < field.width {
        buffer[(field.x + cursor, field.y)]
            .set_style(Style::default().add_modifier(Modifier::REVERSED));
    }
}

fn selected_style(palette: &Palette, focused: bool) -> Style {
    if focused {
        Style::default()
            .fg(palette.accent_foreground())
            .bg(palette.accent)
    } else {
        Style::default().fg(palette.text).bg(palette.surface0)
    }
}

fn clamp_scroll(selected: usize, scroll: &mut usize, total: usize, height: usize) {
    let height = height.max(1);
    *scroll = (*scroll).min(total.saturating_sub(height));
    if selected < *scroll {
        *scroll = selected;
    } else if selected >= *scroll + height {
        *scroll = selected + 1 - height;
    }
}

fn render_tree(buffer: &mut Buffer, body: Rect, files: &mut FilesPanel, palette: &Palette) {
    let rows = files.rows();
    files.selected = files.selected.min(rows.len().saturating_sub(1));
    clamp_scroll(
        files.selected,
        &mut files.scroll,
        rows.len(),
        usize::from(body.height),
    );
    let tree_focused = files.focus == Some(FilesFocus::Tree);
    let base = Style::default().fg(palette.text).bg(palette.sidebar_bg);
    for (index, row) in rows
        .iter()
        .enumerate()
        .skip(files.scroll)
        .take(usize::from(body.height))
    {
        let y = body.y + (index - files.scroll) as u16;
        let rect = Rect::new(body.x, y, body.width, 1);
        files.hits.rows.push((rect, index));
        let selected = index == files.selected;
        let row_style = if selected {
            selected_style(palette, tree_focused)
        } else {
            base
        };
        buffer.set_style(rect, row_style);
        let indent = 1 + row.depth.saturating_mul(2);
        let x = body.x.saturating_add(indent);
        let right = body.right();
        match &row.kind {
            FileRowKind::Entry {
                entry,
                expanded,
                looped,
            } => {
                let marker = if *looped {
                    "↻ "
                } else if entry.is_dir() {
                    if *expanded {
                        "▾ "
                    } else {
                        "▸ "
                    }
                } else {
                    "  "
                };
                let name_style = if selected {
                    row_style
                } else if entry.broken {
                    row_style.fg(palette.red)
                } else if entry.hidden() {
                    row_style.fg(palette.overlay0)
                } else if entry.is_dir() {
                    row_style.fg(palette.blue)
                } else {
                    row_style
                };
                let x = super::render::put_segment(
                    buffer,
                    x,
                    y,
                    right,
                    marker,
                    if selected {
                        row_style
                    } else {
                        row_style.fg(palette.overlay0)
                    },
                );
                let x = super::render::put_segment(buffer, x, y, right, &entry.name, name_style);
                if let Some(target) = entry.link_target.as_ref() {
                    let link_style = if selected {
                        row_style
                    } else if entry.broken {
                        row_style.fg(palette.red)
                    } else {
                        row_style.fg(palette.overlay0)
                    };
                    super::render::put_segment(
                        buffer,
                        x,
                        y,
                        right,
                        &format!(" → {target}"),
                        link_style,
                    );
                }
            }
            FileRowKind::More(count) => {
                super::render::put_segment(
                    buffer,
                    x,
                    y,
                    right,
                    &format!("  … {count} more"),
                    row_style.fg(palette.overlay0),
                );
            }
            FileRowKind::Error(error) => {
                super::render::put_segment(
                    buffer,
                    x,
                    y,
                    right,
                    &format!("  cannot list: {error}"),
                    row_style.fg(palette.red),
                );
            }
        }
    }
    if rows.is_empty() {
        put_text(
            buffer,
            body.x + 1,
            body.y,
            body.width.saturating_sub(1),
            "empty folder",
            base.fg(palette.overlay0),
        );
    }
}

fn render_search_results(
    buffer: &mut Buffer,
    body: Rect,
    files: &mut FilesPanel,
    palette: &Palette,
) {
    let base = Style::default().fg(palette.text).bg(palette.sidebar_bg);
    let truncated = files
        .search
        .list
        .as_ref()
        .is_some_and(|list| list.truncated);
    let status = if files.search.walking() && files.search.list.is_none() {
        Some("searching".to_owned())
    } else if files.search.results.is_empty() {
        Some("no matches".to_owned())
    } else if truncated {
        Some(format!("searched the first {SEARCH_FILE_CAP} files"))
    } else {
        None
    };
    let list_height = body
        .height
        .saturating_sub(u16::from(status.is_some()))
        .max(u16::from(files.search.results.is_empty()));
    let total = files.search.results.len();
    files.search.selected = files.search.selected.min(total.saturating_sub(1));
    clamp_scroll(
        files.search.selected,
        &mut files.search.scroll,
        total,
        usize::from(list_height),
    );
    let focused = matches!(
        files.focus,
        Some(FilesFocus::Tree) | Some(FilesFocus::Search)
    );
    let list = files.search.list.clone();
    for position in
        files.search.scroll.min(total)..total.min(files.search.scroll + usize::from(list_height))
    {
        let hit = files.search.results[position];
        let Some(entry) = list.as_ref().and_then(|list| list.entries.get(hit.index)) else {
            continue;
        };
        let y = body.y + (position - files.search.scroll) as u16;
        let rect = Rect::new(body.x, y, body.width, 1);
        files.hits.rows.push((rect, position));
        let selected = position == files.search.selected;
        let row_style = if selected {
            selected_style(palette, focused)
        } else {
            base
        };
        buffer.set_style(rect, row_style);
        let suffix = if entry.is_dir { "/" } else { "" };
        let right = body.right();
        let mut x = body.x + 1;
        match hit.range {
            Some((start, end)) => {
                let normal = if entry.is_dir && !selected {
                    row_style.fg(palette.blue)
                } else {
                    row_style
                };
                x = super::render::put_segment(buffer, x, y, right, &entry.rel[..start], normal);
                x = super::render::put_segment(
                    buffer,
                    x,
                    y,
                    right,
                    &entry.rel[start..end],
                    if selected {
                        row_style.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                    } else {
                        row_style.fg(palette.accent).add_modifier(Modifier::BOLD)
                    },
                );
                x = super::render::put_segment(buffer, x, y, right, &entry.rel[end..], normal);
            }
            None => {
                x = super::render::put_segment(buffer, x, y, right, &entry.rel, row_style);
            }
        }
        super::render::put_segment(buffer, x, y, right, suffix, row_style);
    }
    if let Some(status) = status {
        let y = body.y + list_height.min(body.height.saturating_sub(1));
        let y = if total == 0 { body.y } else { y };
        put_text(
            buffer,
            body.x + 1,
            y,
            body.width.saturating_sub(1),
            &status,
            base.fg(palette.overlay0),
        );
    }
}
