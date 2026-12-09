//! Files panel model: tree listings, root choice, file search index and the
//! column layout. Directory reads and file walks run only on explicit events
//! (open, expand, refresh, search); rendering reads the cached results.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use ratatui::layout::Rect;

use super::file_viewer::FileViewer;
use super::state::ClientShellLayout;
use super::text_editor::TextEditor;
use crate::protocol::ClientShellSnapshot;

pub(super) const FILES_DEFAULT_WIDTH: u16 = 32;
pub(super) const FILES_MIN_WIDTH: u16 = 20;
pub(super) const FILES_MAX_WIDTH: u16 = 100;
/// Columns the pane surface keeps when the panel and viewer are open.
pub(super) const MIN_PANE_COLUMNS: u16 = 20;
pub(super) const VIEWER_MIN_WIDTH: u16 = 30;
pub(super) const FILES_TOGGLE_WIDTH: u16 = 7;
/// The tab bar keeps the toggle only when it is at least this wide.
const FILES_TOGGLE_MIN_TAB_BAR: u16 = 24;
/// Entries one directory listing keeps; the rest show as "… N more".
pub(super) const DIR_ENTRY_CAP: usize = 5_000;
/// Entries the search index keeps per root.
pub(super) const SEARCH_FILE_CAP: usize = 50_000;
/// Results one query shows.
pub(super) const SEARCH_RESULT_CAP: usize = 500;
/// The index has no file watcher, so a cached list expires.
pub(super) const SEARCH_LIST_TTL: Duration = Duration::from_secs(60);
/// Directories the search walk never enters.
pub(super) const SEARCH_SKIPPED_DIRS: [&str; 4] = [".git", "node_modules", "target", ".worktrees"];
const AGENT_MRU_CAP: usize = 16;
/// Header row plus search row above the tree body.
pub(super) const FILES_HEADER_ROWS: u16 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileKind {
    Dir,
    File,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileEntry {
    pub(super) name: String,
    /// Path as listed; a symlink keeps its own path, not its target.
    pub(super) path: PathBuf,
    /// Kind of the resolved entry; a broken link is `Other`.
    pub(super) kind: FileKind,
    pub(super) link_target: Option<String>,
    pub(super) broken: bool,
}

impl FileEntry {
    pub(super) fn hidden(&self) -> bool {
        self.name.starts_with('.')
    }

    pub(super) fn is_dir(&self) -> bool {
        self.kind == FileKind::Dir && !self.broken
    }

    pub(super) fn openable(&self) -> bool {
        self.kind == FileKind::File && !self.broken
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct DirListing {
    pub(super) entries: Vec<FileEntry>,
    /// Entries past `DIR_ENTRY_CAP` that are not listed.
    pub(super) more: usize,
    pub(super) error: Option<String>,
    /// Resolved path, used to stop a symlink loop from expanding forever.
    pub(super) canonical: Option<PathBuf>,
}

/// Reads one directory: directories first, then files, by case-insensitive name.
pub(super) fn read_dir_listing(path: &Path) -> DirListing {
    read_dir_listing_capped(path, DIR_ENTRY_CAP)
}

pub(super) fn read_dir_listing_capped(path: &Path, cap: usize) -> DirListing {
    let canonical = std::fs::canonicalize(path).ok();
    let reader = match std::fs::read_dir(path) {
        Ok(reader) => reader,
        Err(error) => {
            return DirListing {
                error: Some(error.kind().to_string()),
                canonical,
                ..DirListing::default()
            }
        }
    };
    let mut entries = Vec::new();
    let mut more = 0;
    for item in reader.flatten() {
        if entries.len() >= cap {
            more += 1;
            continue;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        let entry_path = item.path();
        let is_link = item.file_type().is_ok_and(|kind| kind.is_symlink());
        let (kind, broken) = match std::fs::metadata(&entry_path) {
            Ok(meta) if meta.is_dir() => (FileKind::Dir, false),
            Ok(meta) if meta.is_file() => (FileKind::File, false),
            Ok(_) => (FileKind::Other, false),
            Err(_) => (FileKind::Other, is_link),
        };
        let link_target = is_link
            .then(|| std::fs::read_link(&entry_path).ok())
            .flatten()
            .map(|target| target.display().to_string());
        entries.push(FileEntry {
            name,
            path: entry_path,
            kind,
            link_target,
            broken,
        });
    }
    entries.sort_by(|left, right| {
        right
            .is_dir()
            .cmp(&left.is_dir())
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.name.cmp(&right.name))
    });
    DirListing {
        entries,
        more,
        error: None,
        canonical,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum FileRowKind {
    Entry {
        entry: FileEntry,
        expanded: bool,
        /// A directory that resolves to one of its own ancestors.
        looped: bool,
    },
    More(usize),
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileRow {
    pub(super) depth: u16,
    pub(super) kind: FileRowKind,
}

impl FileRow {
    pub(super) fn entry(&self) -> Option<&FileEntry> {
        match &self.kind {
            FileRowKind::Entry { entry, .. } => Some(entry),
            _ => None,
        }
    }
}

/// Visible tree rows under `root` from cached listings only.
pub(super) fn tree_rows(
    root: &Path,
    listings: &HashMap<PathBuf, DirListing>,
    expanded: &HashSet<PathBuf>,
) -> Vec<FileRow> {
    let mut rows = Vec::new();
    let Some(listing) = listings.get(root) else {
        return rows;
    };
    let mut ancestors = listing.canonical.iter().cloned().collect::<Vec<_>>();
    push_listing_rows(listing, 0, listings, expanded, &mut ancestors, &mut rows);
    rows
}

fn push_listing_rows(
    listing: &DirListing,
    depth: u16,
    listings: &HashMap<PathBuf, DirListing>,
    expanded: &HashSet<PathBuf>,
    ancestors: &mut Vec<PathBuf>,
    rows: &mut Vec<FileRow>,
) {
    if let Some(error) = listing.error.as_ref() {
        rows.push(FileRow {
            depth,
            kind: FileRowKind::Error(error.clone()),
        });
    }
    for entry in &listing.entries {
        let is_expanded = entry.is_dir() && expanded.contains(&entry.path);
        let child = is_expanded.then(|| listings.get(&entry.path)).flatten();
        let looped = child
            .and_then(|child| child.canonical.as_ref())
            .is_some_and(|canonical| ancestors.contains(canonical));
        rows.push(FileRow {
            depth,
            kind: FileRowKind::Entry {
                entry: entry.clone(),
                expanded: is_expanded && !looped,
                looped,
            },
        });
        if let (Some(child), false) = (child, looped) {
            let pushed = child.canonical.clone();
            if let Some(canonical) = pushed.clone() {
                ancestors.push(canonical);
            }
            push_listing_rows(
                child,
                depth.saturating_add(1),
                listings,
                expanded,
                ancestors,
                rows,
            );
            if pushed.is_some() {
                ancestors.pop();
            }
        }
    }
    if listing.more > 0 {
        rows.push(FileRow {
            depth,
            kind: FileRowKind::More(listing.more),
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchEntry {
    /// Root-relative, `/`-separated.
    pub(super) rel: String,
    pub(super) is_dir: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct FileList {
    pub(super) entries: Vec<SearchEntry>,
    pub(super) truncated: bool,
}

/// Every file and directory under `root`, at most `cap`. Skips VCS, dependency
/// and build directories and never follows a directory symlink.
pub(super) fn walk_files(root: &Path, cap: usize) -> FileList {
    let mut list = FileList::default();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(reader) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children = reader
            .flatten()
            .map(|item| {
                let name = item.file_name().to_string_lossy().into_owned();
                // DirEntry::file_type does not follow symlinks.
                let is_dir = item.file_type().is_ok_and(|kind| kind.is_dir());
                (name, is_dir)
            })
            .collect::<Vec<_>>();
        children.sort();
        let mut subdirs = Vec::new();
        for (name, is_dir) in children {
            if is_dir && SEARCH_SKIPPED_DIRS.contains(&name.as_str()) {
                continue;
            }
            if list.entries.len() >= cap {
                list.truncated = true;
                return list;
            }
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if is_dir {
                subdirs.push((dir.join(&name), rel.clone()));
            }
            list.entries.push(SearchEntry { rel, is_dir });
        }
        stack.extend(subdirs.into_iter().rev());
    }
    list
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SearchHit {
    pub(super) index: usize,
    /// Byte range of the match in `rel`, when it maps one to one.
    pub(super) range: Option<(usize, usize)>,
}

/// Case-insensitive substring matches on the relative path. Name matches rank
/// first, then shorter paths.
pub(super) fn search_matches(list: &FileList, query: &str, cap: usize) -> Vec<SearchHit> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits = list
        .entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let lower = entry.rel.to_lowercase();
            let start = lower.find(&query)?;
            let name_start = lower.rfind('/').map_or(0, |slash| slash + 1);
            let range = (lower.len() == entry.rel.len()).then_some((start, start + query.len()));
            Some((start < name_start, entry.rel.len(), index, range))
        })
        .collect::<Vec<_>>();
    hits.sort_by_key(|(path_only, len, index, _)| (*path_only, *len, *index));
    hits.truncate(cap);
    hits.into_iter()
        .map(|(_, _, index, range)| SearchHit { index, range })
        .collect()
}

struct CachedFileList {
    at: Instant,
    list: Arc<FileList>,
}

struct PendingWalk {
    root: PathBuf,
    rx: mpsc::Receiver<FileList>,
}

#[derive(Default)]
pub(super) struct FileSearch {
    pub(super) query: TextEditor,
    pub(super) selected: usize,
    pub(super) scroll: usize,
    pub(super) results: Vec<SearchHit>,
    /// List the results index into.
    pub(super) list: Option<Arc<FileList>>,
    lists: HashMap<PathBuf, CachedFileList>,
    pending: Option<PendingWalk>,
}

impl FileSearch {
    pub(super) fn active(&self) -> bool {
        !self.query.as_str().trim().is_empty()
    }

    pub(super) fn walking(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn result_entry(&self, position: usize) -> Option<&SearchEntry> {
        let hit = self.results.get(position)?;
        self.list.as_ref()?.entries.get(hit.index)
    }

    /// Recomputes results for `root`, starting a background walk when no fresh
    /// list is cached.
    pub(super) fn refresh(&mut self, root: Option<&Path>, now: Instant) {
        self.selected = 0;
        self.scroll = 0;
        self.results.clear();
        self.list = None;
        let Some(root) = root.filter(|_| self.active()) else {
            return;
        };
        match self.lists.get(root) {
            Some(cached) if now.duration_since(cached.at) < SEARCH_LIST_TTL => {
                let list = cached.list.clone();
                self.results = search_matches(&list, self.query.as_str(), SEARCH_RESULT_CAP);
                self.list = Some(list);
            }
            _ => self.start_walk(root),
        }
    }

    fn start_walk(&mut self, root: &Path) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.root == root)
        {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let walk_root = root.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("herdr-file-search".into())
            .spawn(move || {
                let _ = tx.send(walk_files(&walk_root, SEARCH_FILE_CAP));
            });
        if spawned.is_ok() {
            self.pending = Some(PendingWalk {
                root: root.to_path_buf(),
                rx,
            });
        }
    }

    /// Takes a finished walk. Returns true when results changed.
    pub(super) fn poll(&mut self, root: Option<&Path>, now: Instant) -> bool {
        let Some(pending) = self.pending.as_ref() else {
            return false;
        };
        let list = match pending.rx.try_recv() {
            Ok(list) => list,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                return true;
            }
        };
        let Some(pending) = self.pending.take() else {
            return false;
        };
        self.lists.insert(
            pending.root.clone(),
            CachedFileList {
                at: now,
                list: Arc::new(list),
            },
        );
        if root == Some(pending.root.as_path()) {
            self.refresh(root, now);
        }
        true
    }

    /// Drops the cached list for `root` so the next search walks again.
    pub(super) fn forget(&mut self, root: &Path) {
        self.lists.remove(root);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FilesRootKey {
    pub(super) workspace_id: String,
    pub(super) cwd: String,
    pub(super) worktree: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FilesRoot {
    pub(super) path: PathBuf,
    pub(super) workspace_id: String,
}

/// What decides the root: the focused space and the cwd of its focused pane.
pub(super) fn root_key(snapshot: &ClientShellSnapshot) -> Option<FilesRootKey> {
    let workspace_id = snapshot.focused_workspace_id.as_deref()?;
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == workspace_id)?;
    let pane = snapshot
        .panes
        .iter()
        .filter(|pane| pane.workspace_id == workspace_id)
        .find(|pane| snapshot.focused_pane_id.as_deref() == Some(pane.pane_id.as_str()))
        .or_else(|| {
            snapshot
                .panes
                .iter()
                .find(|pane| pane.workspace_id == workspace_id && pane.focused)
        })
        .or_else(|| {
            snapshot
                .panes
                .iter()
                .find(|pane| pane.workspace_id == workspace_id)
        });
    let cwd = pane
        .and_then(|pane| pane.foreground_cwd.clone().or_else(|| pane.cwd.clone()))
        .unwrap_or_else(|| workspace.new_workspace_cwd.clone());
    (!cwd.is_empty()).then(|| FilesRootKey {
        workspace_id: workspace_id.to_owned(),
        cwd,
        worktree: workspace.worktree.is_some(),
    })
}

/// A worktree space roots at its checkout (the nearest ancestor holding
/// `.git`); any other space at the pane cwd.
pub(super) fn resolve_root(key: &FilesRootKey) -> PathBuf {
    let cwd = PathBuf::from(&key.cwd);
    if key.worktree {
        if let Some(checkout) = cwd
            .ancestors()
            .find(|candidate| candidate.join(".git").exists())
        {
            return checkout.to_path_buf();
        }
    }
    cwd
}

/// Root-relative, `/`-separated path; a path outside the root stays absolute.
pub(super) fn relative_path(root: Option<&Path>, path: &Path) -> String {
    match root.and_then(|root| path.strip_prefix(root).ok()) {
        Some(rel) if rel.as_os_str().is_empty() => ".".into(),
        Some(rel) => rel
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        None => path.display().to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FilesFocus {
    Tree,
    Search,
    Viewer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FilesDrag {
    PanelWidth,
    ViewerWidth,
    ViewerLines,
}

#[derive(Default)]
pub(super) struct FilesHits {
    pub(super) toggle: Rect,
    pub(super) panel: Rect,
    pub(super) border: Rect,
    pub(super) close: Rect,
    pub(super) search: Rect,
    pub(super) body: Rect,
    /// Visible body rows and the tree row or search result each shows.
    pub(super) rows: Vec<(Rect, usize)>,
    pub(super) viewer: Rect,
    /// The viewer's separator, on the edge facing the panes.
    pub(super) viewer_border: Rect,
    pub(super) viewer_close: Rect,
    pub(super) viewer_body: Rect,
}

/// An editor pane opened from the viewer. The viewer is stashed while the
/// pane is on screen and comes back, reloaded, when the pane is gone.
#[derive(Clone, Debug, Default)]
pub(super) struct FileEditSession {
    /// The editor pane, once the endpoint answered.
    pub(super) pane_id: Option<String>,
    pub(super) stashed: Option<FileViewer>,
}

pub(super) struct FilesPanel {
    pub(super) open: bool,
    pub(super) open_manual: bool,
    pub(super) width: u16,
    pub(super) width_manual: bool,
    /// Viewer width set by dragging its edge; `None` splits the free columns evenly.
    pub(super) viewer_width: Option<u16>,
    pub(super) focus: Option<FilesFocus>,
    pub(super) root_key: Option<FilesRootKey>,
    pub(super) root: Option<FilesRoot>,
    pub(super) listings: HashMap<PathBuf, DirListing>,
    pub(super) expanded: HashSet<PathBuf>,
    pub(super) selected: usize,
    pub(super) scroll: usize,
    pub(super) search: FileSearch,
    pub(super) viewer: Option<FileViewer>,
    /// The viewed file open in an external editor pane.
    pub(super) edit: Option<FileEditSession>,
    /// Resolves the editor command; tests replace it.
    pub(super) editor: fn() -> Option<Vec<String>>,
    pub(super) drag: Option<FilesDrag>,
    /// Agent pane ids, most recently focused first.
    pub(super) agent_mru: VecDeque<String>,
    pub(super) hits: FilesHits,
}

impl FilesPanel {
    pub(super) fn new(open: Option<bool>, width: Option<u16>, viewer_width: Option<u16>) -> Self {
        Self {
            open: open.unwrap_or(false),
            open_manual: open.is_some(),
            width: width
                .unwrap_or(FILES_DEFAULT_WIDTH)
                .clamp(FILES_MIN_WIDTH, FILES_MAX_WIDTH),
            width_manual: width.is_some(),
            viewer_width: viewer_width.map(|width| width.max(VIEWER_MIN_WIDTH)),
            focus: None,
            root_key: None,
            root: None,
            listings: HashMap::new(),
            expanded: HashSet::new(),
            selected: 0,
            scroll: 0,
            search: FileSearch::default(),
            viewer: None,
            edit: None,
            editor: super::file_viewer::default_editor,
            drag: None,
            agent_mru: VecDeque::new(),
            hits: FilesHits::default(),
        }
    }

    pub(super) fn root_path(&self) -> Option<&Path> {
        self.root.as_ref().map(|root| root.path.as_path())
    }

    pub(super) fn rows(&self) -> Vec<FileRow> {
        self.root_path()
            .map(|root| tree_rows(root, &self.listings, &self.expanded))
            .unwrap_or_default()
    }

    /// Replaces the root, dropping tree state for the old one.
    pub(super) fn set_root(&mut self, root: Option<FilesRoot>) {
        if self.root.as_ref().map(|root| &root.path) == root.as_ref().map(|root| &root.path) {
            self.root = root;
            return;
        }
        self.root = root;
        self.listings.clear();
        self.expanded.clear();
        self.selected = 0;
        self.scroll = 0;
        if let Some(path) = self.root_path().map(Path::to_path_buf) {
            self.listings.insert(path.clone(), read_dir_listing(&path));
        }
        let root = self.root_path().map(Path::to_path_buf);
        self.search.refresh(root.as_deref(), Instant::now());
    }

    /// Expands a directory, listing it on first use.
    pub(super) fn expand(&mut self, path: &Path) {
        if !self.listings.contains_key(path) {
            self.listings
                .insert(path.to_path_buf(), read_dir_listing(path));
        }
        self.expanded.insert(path.to_path_buf());
    }

    pub(super) fn collapse(&mut self, path: &Path) {
        self.expanded.remove(path);
    }

    /// Rereads the root and every expanded directory.
    pub(super) fn refresh(&mut self) {
        let Some(root) = self.root_path().map(Path::to_path_buf) else {
            return;
        };
        let mut paths = vec![root.clone()];
        paths.extend(self.expanded.iter().cloned());
        self.listings.clear();
        for path in paths {
            let listing = read_dir_listing(&path);
            self.listings.insert(path, listing);
        }
        self.search.forget(&root);
        self.search.refresh(Some(&root), Instant::now());
    }

    /// Expands every ancestor of `path` under the root and selects its row.
    pub(super) fn reveal(&mut self, path: &Path) {
        let Some(root) = self.root_path().map(Path::to_path_buf) else {
            return;
        };
        let Ok(rel) = path.strip_prefix(&root) else {
            return;
        };
        let mut current = root;
        let mut parts = rel.components().peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            current.push(part);
            self.expand(&current);
        }
        if let Some(index) = self
            .rows()
            .iter()
            .position(|row| row.entry().is_some_and(|entry| entry.path == path))
        {
            self.selected = index;
        }
    }

    pub(super) fn note_focused_pane(&mut self, snapshot: &ClientShellSnapshot) {
        let Some(pane_id) = snapshot.focused_pane_id.as_deref() else {
            return;
        };
        if !snapshot.agents.iter().any(|agent| agent.pane_id == pane_id) {
            return;
        }
        if self.agent_mru.front().map(String::as_str) == Some(pane_id) {
            return;
        }
        self.agent_mru.retain(|id| id != pane_id);
        self.agent_mru.push_front(pane_id.to_owned());
        self.agent_mru.truncate(AGENT_MRU_CAP);
    }
}

/// Agents of `workspace_id` as (pane id, label), last focused first.
pub(super) fn mention_agents(
    snapshot: &ClientShellSnapshot,
    workspace_id: &str,
    mru: &VecDeque<String>,
) -> Vec<(String, String)> {
    let mut agents = snapshot
        .agents
        .iter()
        .enumerate()
        .filter(|(_, agent)| agent.workspace_id == workspace_id)
        .map(|(index, agent)| {
            let rank = mru
                .iter()
                .position(|id| *id == agent.pane_id)
                .unwrap_or(usize::MAX);
            let name = agent
                .display_agent
                .as_deref()
                .or(agent.name.as_deref())
                .or(agent.agent.as_deref())
                .unwrap_or("agent");
            let pane_label = snapshot
                .panes
                .iter()
                .find(|pane| pane.pane_id == agent.pane_id)
                .and_then(|pane| pane.label.as_deref());
            let tab_label = snapshot
                .tabs
                .iter()
                .find(|tab| tab.tab_id == agent.tab_id)
                .map(|tab| tab.label.as_str());
            let label = match (pane_label.or(agent.title.as_deref()), tab_label) {
                (Some(detail), _) => format!("{name} · {detail}"),
                (None, Some(tab)) => format!("{name} · tab {tab}"),
                (None, None) => name.to_owned(),
            };
            (rank, index, agent.pane_id.clone(), label)
        })
        .collect::<Vec<_>>();
    agents.sort_by_key(|(rank, index, _, _)| (*rank, *index));
    agents
        .into_iter()
        .map(|(_, _, pane_id, label)| (pane_id, label))
        .collect()
}

/// Carves the files panel and viewer out of the right side of the pane
/// surface and reserves the toggle at the tab bar's right edge. The viewer
/// takes `viewer_width` columns, or half the free columns when unset, and
/// always leaves the panes `MIN_PANE_COLUMNS`.
pub(super) fn carve_files_columns(
    mut layout: ClientShellLayout,
    panel_width: Option<u16>,
    viewer_open: bool,
    viewer_width: Option<u16>,
) -> ClientShellLayout {
    if !layout.mobile_header.is_empty() {
        return layout;
    }
    if layout.tab_bar.height > 0 && layout.tab_bar.width >= FILES_TOGGLE_MIN_TAB_BAR {
        layout.tab_bar.width -= FILES_TOGGLE_WIDTH;
        layout.files_toggle = Rect::new(
            layout.tab_bar.right(),
            layout.tab_bar.y,
            FILES_TOGGLE_WIDTH,
            1,
        );
    }
    let Some(width) = panel_width else {
        return layout;
    };
    let pane = layout.pane_surface;
    let panel = width
        .clamp(FILES_MIN_WIDTH, FILES_MAX_WIDTH)
        .min(pane.width.saturating_sub(MIN_PANE_COLUMNS));
    if panel < 8 || pane.height == 0 {
        return layout;
    }
    let remaining = pane.width - panel;
    let viewer = if viewer_open {
        let wanted = viewer_width.unwrap_or(remaining / 2).max(VIEWER_MIN_WIDTH);
        let room = remaining.saturating_sub(MIN_PANE_COLUMNS);
        if room >= VIEWER_MIN_WIDTH {
            wanted.min(room)
        } else {
            0
        }
    } else {
        0
    };
    layout.pane_surface.width = remaining - viewer;
    layout.file_viewer = Rect::new(pane.x + remaining - viewer, pane.y, viewer, pane.height);
    layout.files_panel = Rect::new(pane.x + remaining, pane.y, panel, pane.height);
    layout
}
