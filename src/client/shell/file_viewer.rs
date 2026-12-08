//! Read-only file viewer: one file loaded on open, whole-line selection, and
//! the mention fragment for the selected lines. Nothing here writes files;
//! editing hands the file to an external terminal editor.

use std::path::{Path, PathBuf};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::render::{display_width, put_text};
use crate::app::state::Palette;

/// Files above this size show a notice instead of content.
pub(super) const VIEWER_MAX_BYTES: u64 = 2 * 1024 * 1024;
const TAB_WIDTH: usize = 4;
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ViewerContent {
    Lines(Vec<String>),
    Notice(String),
}

#[derive(Clone, Debug)]
pub(super) struct FileViewer {
    /// Path as opened; a symlink keeps its own path.
    pub(super) path: PathBuf,
    pub(super) content: ViewerContent,
    pub(super) scroll: usize,
    pub(super) cursor: usize,
    /// Fixed end of the selection; the cursor is the moving end.
    pub(super) anchor: Option<usize>,
    /// Body rows at the last render, for paging and keeping the cursor visible.
    pub(super) view_rows: usize,
    /// One-line notice shown in the header until the next viewer key.
    pub(super) status: Option<String>,
}

impl FileViewer {
    pub(super) fn load(path: &Path) -> Self {
        Self::with_content(path.to_path_buf(), read_content(path))
    }

    /// Reads the file again. Scroll and cursor stay where they were as far as
    /// the new content allows; the selection is dropped.
    pub(super) fn reload(&mut self) {
        self.content = read_content(&self.path);
        self.anchor = None;
        self.status = None;
        self.cursor = self.cursor.min(self.line_count().saturating_sub(1));
        self.scroll = self.scroll.min(self.max_scroll());
    }

    pub(super) fn with_content(path: PathBuf, content: ViewerContent) -> Self {
        Self {
            path,
            content,
            scroll: 0,
            cursor: 0,
            anchor: None,
            view_rows: 1,
            status: None,
        }
    }

    pub(super) fn line_count(&self) -> usize {
        match &self.content {
            ViewerContent::Lines(lines) => lines.len(),
            ViewerContent::Notice(_) => 0,
        }
    }

    /// Selected lines, 0-based and inclusive, smallest first.
    pub(super) fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        Some((anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    /// `#L13` or `#L13-14` for the selection, empty without one.
    pub(super) fn mention_fragment(&self) -> String {
        lines_fragment(self.selection())
    }

    pub(super) fn select_line(&mut self, line: usize) {
        let Some(last) = self.line_count().checked_sub(1) else {
            return;
        };
        self.cursor = line.min(last);
        self.anchor = Some(self.cursor);
        self.reveal_cursor();
    }

    pub(super) fn extend_to(&mut self, line: usize) {
        let Some(last) = self.line_count().checked_sub(1) else {
            return;
        };
        self.anchor.get_or_insert(self.cursor);
        self.cursor = line.min(last);
        self.reveal_cursor();
    }

    /// Moves the cursor; `extend` grows the selection, otherwise it is dropped.
    pub(super) fn move_cursor(&mut self, delta: isize, extend: bool) {
        let Some(last) = self.line_count().checked_sub(1) else {
            self.scroll_by(delta);
            return;
        };
        let target = self.cursor.saturating_add_signed(delta).min(last);
        if extend {
            self.extend_to(target);
        } else {
            self.anchor = None;
            self.cursor = target;
            self.reveal_cursor();
        }
    }

    pub(super) fn scroll_by(&mut self, delta: isize) {
        let max = self.max_scroll();
        self.scroll = self.scroll.saturating_add_signed(delta).min(max);
    }

    pub(super) fn max_scroll(&self) -> usize {
        self.line_count().saturating_sub(self.view_rows.max(1))
    }

    fn reveal_cursor(&mut self) {
        let rows = self.view_rows.max(1);
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if self.cursor >= self.scroll + rows {
            self.scroll = self.cursor + 1 - rows;
        }
    }
}

fn read_content(path: &Path) -> ViewerContent {
    match std::fs::metadata(path) {
        Err(error) => ViewerContent::Notice(format!("cannot read file: {}", error.kind())),
        Ok(meta) if meta.len() > VIEWER_MAX_BYTES => ViewerContent::Notice(format!(
            "file is larger than {} MB; open it with the default app",
            VIEWER_MAX_BYTES / (1024 * 1024)
        )),
        Ok(_) => match std::fs::read(path) {
            Ok(bytes) => content_from_bytes(&bytes),
            Err(error) => ViewerContent::Notice(format!("cannot read file: {}", error.kind())),
        },
    }
}

/// Editor command for `$VISUAL`, else `$EDITOR`, else `micro`, else `nano`:
/// the first whose program `find` resolves. The program is replaced by its
/// resolved path; arguments in the variable are kept.
pub(super) fn resolve_editor(
    visual: Option<&str>,
    editor: Option<&str>,
    find: impl Fn(&str) -> Option<PathBuf>,
) -> Option<Vec<String>> {
    [visual, editor, Some("micro"), Some("nano")]
        .into_iter()
        .flatten()
        .find_map(|candidate| {
            let mut words = candidate.split_whitespace();
            let program = find(words.next()?)?;
            Some(
                std::iter::once(program.display().to_string())
                    .chain(words.map(str::to_owned))
                    .collect(),
            )
        })
}

/// A program path as given when it has a slash, otherwise the first match on `PATH`.
pub(super) fn find_on_path(program: &str) -> Option<PathBuf> {
    if program.contains(std::path::is_separator) {
        let path = PathBuf::from(program);
        return path.is_file().then_some(path);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

/// The editor from this process's environment.
pub(super) fn default_editor() -> Option<Vec<String>> {
    let visual = std::env::var("VISUAL").ok();
    let editor = std::env::var("EDITOR").ok();
    resolve_editor(visual.as_deref(), editor.as_deref(), find_on_path)
}

/// The editor command followed by the file as one argument.
pub(super) fn editor_argv(editor: &[String], file: &Path) -> Vec<String> {
    editor
        .iter()
        .cloned()
        .chain(std::iter::once(file.display().to_string()))
        .collect()
}

/// Whether the start of the file has no NUL byte.
pub(super) fn is_text_file(path: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut head = Vec::with_capacity(BINARY_SNIFF_BYTES);
    std::fs::File::open(path)?
        .take(BINARY_SNIFF_BYTES as u64)
        .read_to_end(&mut head)?;
    Ok(!head.contains(&0))
}

pub(super) fn lines_fragment(selection: Option<(usize, usize)>) -> String {
    match selection {
        None => String::new(),
        Some((start, end)) if start == end => format!("#L{}", start + 1),
        Some((start, end)) => format!("#L{}-{}", start + 1, end + 1),
    }
}

pub(super) fn content_from_bytes(bytes: &[u8]) -> ViewerContent {
    if bytes.len() as u64 > VIEWER_MAX_BYTES {
        return ViewerContent::Notice(format!(
            "file is larger than {} MB; open it with the default app",
            VIEWER_MAX_BYTES / (1024 * 1024)
        ));
    }
    if bytes[..bytes.len().min(BINARY_SNIFF_BYTES)].contains(&0) {
        return ViewerContent::Notice("binary file; open it with the default app".into());
    }
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text
        .split('\n')
        .map(|line| expand_line(line.strip_suffix('\r').unwrap_or(line)))
        .collect::<Vec<_>>();
    if lines.len() > 1 && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    ViewerContent::Lines(lines)
}

fn expand_line(line: &str) -> String {
    if !line.contains('\t') && !line.chars().any(char::is_control) {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len());
    let mut column = 0;
    for ch in line.chars() {
        if ch == '\t' {
            let spaces = TAB_WIDTH - column % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else if ch.is_control() {
            out.push('?');
            column += 1;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    out
}

/// Hit areas of one rendered viewer.
pub(super) struct ViewerRender {
    pub(super) close: Rect,
    pub(super) body: Rect,
}

pub(super) fn render_viewer(
    buffer: &mut Buffer,
    area: Rect,
    viewer: &mut FileViewer,
    title: &str,
    focused: bool,
    palette: &Palette,
) -> ViewerRender {
    let base = Style::default().fg(palette.text).bg(palette.panel_bg);
    buffer.set_style(area, base);
    for y in area.y..area.bottom() {
        put_text(
            buffer,
            area.x,
            y,
            1,
            "│",
            Style::default()
                .fg(palette.surface_dim)
                .bg(palette.panel_bg),
        );
    }
    let inner = Rect::new(
        area.x.saturating_add(1),
        area.y,
        area.width.saturating_sub(1),
        area.height,
    );
    if inner.width < 4 || inner.height == 0 {
        return ViewerRender {
            close: Rect::default(),
            body: Rect::default(),
        };
    }
    let close = Rect::new(inner.right().saturating_sub(3), inner.y, 3, 1);
    let title_style = Style::default()
        .fg(if focused {
            palette.accent
        } else {
            palette.overlay1
        })
        .bg(palette.panel_bg)
        .add_modifier(Modifier::BOLD);
    let fragment = viewer.mention_fragment();
    let header = format!(" {title}{fragment}");
    put_text(
        buffer,
        inner.x,
        inner.y,
        inner.width.saturating_sub(close.width),
        &header,
        title_style,
    );
    if let Some(status) = viewer.status.as_deref() {
        let used = display_width(&header).saturating_add(1);
        put_text(
            buffer,
            inner.x.saturating_add(used),
            inner.y,
            inner.width.saturating_sub(close.width).saturating_sub(used),
            &format!("· {status}"),
            Style::default().fg(palette.overlay0).bg(palette.panel_bg),
        );
    }
    put_text(
        buffer,
        close.x,
        close.y,
        close.width,
        " × ",
        Style::default().fg(palette.overlay1).bg(palette.panel_bg),
    );
    let body = Rect::new(
        inner.x,
        inner.y.saturating_add(1),
        inner.width,
        inner.height.saturating_sub(1),
    );
    viewer.view_rows = usize::from(body.height).max(1);
    viewer.scroll = viewer.scroll.min(viewer.max_scroll());
    match &viewer.content {
        ViewerContent::Notice(notice) => {
            put_text(
                buffer,
                body.x.saturating_add(1),
                body.y,
                body.width.saturating_sub(1),
                notice,
                Style::default().fg(palette.overlay0).bg(palette.panel_bg),
            );
        }
        ViewerContent::Lines(lines) => {
            let gutter = display_width(&lines.len().to_string()).saturating_add(1);
            let selection = viewer.selection();
            for (offset, line) in lines
                .iter()
                .enumerate()
                .skip(viewer.scroll)
                .take(usize::from(body.height))
            {
                let y = body.y + (offset - viewer.scroll) as u16;
                let selected =
                    selection.is_some_and(|(start, end)| offset >= start && offset <= end);
                let row_style = if selected {
                    Style::default().fg(palette.text).bg(palette.surface1)
                } else {
                    base
                };
                buffer.set_style(Rect::new(body.x, y, body.width, 1), row_style);
                let number_style = if focused && offset == viewer.cursor {
                    row_style.fg(palette.accent)
                } else {
                    row_style.fg(palette.overlay0)
                };
                put_text(
                    buffer,
                    body.x,
                    y,
                    gutter,
                    &format!("{:>width$} ", offset + 1, width = usize::from(gutter) - 1),
                    number_style,
                );
                put_text(
                    buffer,
                    body.x.saturating_add(gutter),
                    y,
                    body.width.saturating_sub(gutter),
                    line,
                    row_style,
                );
            }
        }
    }
    ViewerRender { close, body }
}
