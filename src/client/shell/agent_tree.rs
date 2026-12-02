//! Agents panel presentation state: List/Tree mode, the agent tree that
//! follows the space tree, and the agent search field. Entries are cached per
//! snapshot, mode, sort, search and collapse state so frames reuse them.

use std::borrow::Cow;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use super::space_list::{space_entries, SpaceListMode, SpaceListView};
use super::*;
use crate::api::schema::AgentStatus;

/// Deepest agent nesting level drawn; deeper agents share this depth.
const MAX_AGENT_DEPTH: u8 = 31;

/// The agents panel reuses the space list's `list` / `tree` modes and labels,
/// but keeps its own preference.
pub(super) type AgentPanelMode = SpaceListMode;

/// Open agent search: the typed query and the row Enter focuses.
pub(super) struct AgentSearch {
    pub(super) query: TextEditor,
    pub(super) selected: Option<String>,
}

impl AgentSearch {
    /// Lowercased query, `None` while it is empty.
    pub(super) fn filter(&self) -> Option<String> {
        let query = self.query.as_str();
        (!query.is_empty()).then(|| query.to_lowercase())
    }
}

/// One agents panel row: which agent, where it sits in the tree and the
/// status it shows.
#[derive(Clone)]
pub(super) struct AgentPanelEntry {
    pub(super) pane_id: String,
    /// Tree shape (depth, guides, toggle, dimmed). Flat in List mode.
    pub(super) shape: WorkspaceEntry,
    /// The agent's status; a collapsed tree row shows the most urgent status
    /// of itself and its hidden descendants.
    pub(super) status: AgentStatus,
}

#[derive(Clone, PartialEq, Eq)]
struct AgentPanelKey {
    boot_id: String,
    revision: u64,
    snapshot_epoch: u64,
    mode: AgentPanelMode,
    sort: crate::config::AgentPanelSortConfig,
    filter: Option<String>,
    collapsed_digest: u64,
}

/// Agents panel entries of the last built key.
#[derive(Default)]
pub(super) struct AgentPanelCache {
    layout: Option<(AgentPanelKey, Vec<AgentPanelEntry>)>,
    #[cfg(test)]
    pub(super) computations: u64,
}

/// What the agents panel draws in one frame.
pub(super) struct AgentPanelView<'a> {
    pub(super) mode: AgentPanelMode,
    pub(super) search: Option<&'a AgentSearch>,
    pub(super) collapsed: &'a HashSet<String>,
    pub(super) cache: &'a AgentPanelCache,
    pub(super) snapshot_epoch: u64,
}

impl<'a> AgentPanelView<'a> {
    pub(super) fn filter(&self) -> Option<String> {
        self.search.and_then(AgentSearch::filter)
    }

    /// Mode actually drawn: a server-side agent view keeps its own order.
    pub(super) fn effective_mode(&self, snapshot: &ClientShellSnapshot) -> AgentPanelMode {
        effective_mode(self.mode, snapshot)
    }

    fn key(
        &self,
        snapshot: &ClientShellSnapshot,
        sort: crate::config::AgentPanelSortConfig,
    ) -> AgentPanelKey {
        AgentPanelKey {
            boot_id: snapshot.boot_id.clone(),
            revision: snapshot.revision,
            snapshot_epoch: self.snapshot_epoch,
            mode: self.effective_mode(snapshot),
            sort,
            filter: self.filter(),
            collapsed_digest: collapsed_digest(self.collapsed),
        }
    }

    /// Entries to draw: the cached ones when they match this frame's inputs,
    /// otherwise built now.
    pub(super) fn entries(
        &self,
        snapshot: &ClientShellSnapshot,
        sort: crate::config::AgentPanelSortConfig,
    ) -> Cow<'a, [AgentPanelEntry]> {
        let key = self.key(snapshot, sort);
        match &self.cache.layout {
            Some((cached, entries)) if *cached == key => Cow::Borrowed(entries.as_slice()),
            _ => {
                super::space_layout::record_uncached_build();
                Cow::Owned(agent_panel_entries(
                    snapshot,
                    key.mode,
                    sort,
                    key.filter.as_deref(),
                    self.collapsed,
                ))
            }
        }
    }
}

fn effective_mode(mode: AgentPanelMode, snapshot: &ClientShellSnapshot) -> AgentPanelMode {
    if snapshot.agent_view_label.is_some() {
        AgentPanelMode::List
    } else {
        mode
    }
}

/// Order-independent digest of the collapsed agent rows.
fn collapsed_digest(collapsed: &HashSet<String>) -> u64 {
    collapsed
        .iter()
        .fold(collapsed.len() as u64, |digest, key| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut hasher);
            digest ^ hasher.finish()
        })
}

/// Case-insensitive substring match on an agent's name, its space's label or
/// its space's number.
pub(super) fn agent_matches(
    agent: &crate::protocol::ClientShellAgent,
    workspace: Option<&ClientShellWorkspace>,
    query_lower: &str,
) -> bool {
    let contains = |text: &str| text.to_lowercase().contains(query_lower);
    [
        agent.display_agent.as_deref(),
        agent.name.as_deref(),
        agent.agent.as_deref(),
        agent.title.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(contains)
        || workspace.is_some_and(|workspace| {
            contains(&workspace.label)
                || workspace.number.to_string().contains(query_lower)
                || contains(&workspace.workspace_id)
        })
}

/// Builds the agents panel rows for `mode`. List mode keeps today's order and
/// only filters; Tree mode follows the space tree.
pub(super) fn agent_panel_entries(
    snapshot: &ClientShellSnapshot,
    mode: AgentPanelMode,
    sort: crate::config::AgentPanelSortConfig,
    filter: Option<&str>,
    collapsed: &HashSet<String>,
) -> Vec<AgentPanelEntry> {
    match effective_mode(mode, snapshot) {
        AgentPanelMode::List => list_entries(snapshot, sort, filter),
        AgentPanelMode::Tree => tree_entries(snapshot, filter, collapsed),
    }
}

fn workspace_of<'a>(
    snapshot: &'a ClientShellSnapshot,
    agent: &crate::protocol::ClientShellAgent,
) -> Option<&'a ClientShellWorkspace> {
    snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == agent.workspace_id)
}

fn list_entries(
    snapshot: &ClientShellSnapshot,
    sort: crate::config::AgentPanelSortConfig,
    filter: Option<&str>,
) -> Vec<AgentPanelEntry> {
    super::agent_sidebar::ordered_agent_pane_ids(snapshot, sort)
        .into_iter()
        .filter_map(|pane_id| {
            let agent = snapshot
                .agents
                .iter()
                .find(|agent| agent.pane_id == pane_id)?;
            if let Some(filter) = filter {
                if !agent_matches(agent, workspace_of(snapshot, agent), filter) {
                    return None;
                }
            }
            Some((pane_id, agent.agent_status))
        })
        .enumerate()
        .map(|(position, (pane_id, status))| AgentPanelEntry {
            pane_id,
            shape: WorkspaceEntry::flat(position),
            status,
        })
        .collect()
}

/// Agent nodes in space-tree preorder with their parent agent.
struct AgentTreeLinks {
    /// Index into `snapshot.agents` of each node.
    agents: Vec<usize>,
    parent: Vec<Option<usize>>,
    children: Vec<Vec<usize>>,
}

impl AgentTreeLinks {
    /// Agents of one space are siblings. The agents of a descendant space
    /// nest under the last agent of the nearest ancestor space that has
    /// agents, so spaces without agents add no rows but orphan none.
    fn new(snapshot: &ClientShellSnapshot) -> Self {
        let empty = HashSet::new();
        let spaces = space_entries(snapshot, &SpaceListView::new(SpaceListMode::Tree, &empty));
        let mut agents = Vec::new();
        let mut parent = Vec::new();
        let mut children: Vec<Vec<usize>> = Vec::new();
        // (space depth, node descendants of that space nest under)
        let mut ancestors: Vec<(u8, Option<usize>)> = Vec::new();
        for space in &spaces {
            while ancestors
                .last()
                .is_some_and(|(depth, _)| *depth >= space.depth)
            {
                ancestors.pop();
            }
            let inherited = ancestors.last().and_then(|(_, anchor)| *anchor);
            let Some(workspace) = snapshot.workspaces.get(space.index) else {
                continue;
            };
            let mut anchor = inherited;
            for (agent_index, _) in snapshot
                .agents
                .iter()
                .enumerate()
                .filter(|(_, agent)| agent.workspace_id == workspace.workspace_id)
            {
                let node = agents.len();
                agents.push(agent_index);
                parent.push(inherited);
                children.push(Vec::new());
                if let Some(inherited) = inherited {
                    children[inherited].push(node);
                }
                anchor = Some(node);
            }
            ancestors.push((space.depth, anchor));
        }
        Self {
            agents,
            parent,
            children,
        }
    }
}

fn tree_entries(
    snapshot: &ClientShellSnapshot,
    filter: Option<&str>,
    collapsed: &HashSet<String>,
) -> Vec<AgentPanelEntry> {
    struct Frame {
        node: usize,
        depth: u8,
        guides: u32,
        last_child: bool,
    }

    let links = AgentTreeLinks::new(snapshot);
    let count = links.agents.len();
    let agent = |node: usize| &snapshot.agents[links.agents[node]];
    let matches = filter.map(|filter| {
        (0..count)
            .map(|node| agent_matches(agent(node), workspace_of(snapshot, agent(node)), filter))
            .collect::<Vec<_>>()
    });
    // With a filter, keep matches and every ancestor so the path stays visible.
    let keep = matches.as_ref().map(|matches| {
        let mut keep = matches.clone();
        for node in (0..count).filter(|node| matches[*node]) {
            let mut next = links.parent[node];
            while let Some(ancestor) = next.filter(|ancestor| !keep[*ancestor]) {
                keep[ancestor] = true;
                next = links.parent[ancestor];
            }
        }
        keep
    });
    let kept = |node: usize| keep.as_ref().is_none_or(|keep| keep[node]);
    let subtree_status = |root: usize| {
        let mut status = agent(root).agent_status;
        let mut pending = links.children[root].clone();
        while let Some(node) = pending.pop() {
            let candidate = agent(node).agent_status;
            if super::status_priority(candidate) > super::status_priority(status) {
                status = candidate;
            }
            pending.extend_from_slice(&links.children[node]);
        }
        status
    };

    let mut entries = Vec::with_capacity(count);
    let roots = (0..count)
        .filter(|node| links.parent[*node].is_none() && kept(*node))
        .collect::<Vec<_>>();
    let last_root = roots.len().saturating_sub(1);
    let mut stack = roots
        .into_iter()
        .enumerate()
        .rev()
        .map(|(position, node)| Frame {
            node,
            depth: 0,
            guides: 0,
            last_child: position == last_root,
        })
        .collect::<Vec<_>>();
    while let Some(frame) = stack.pop() {
        let children = links.children[frame.node]
            .iter()
            .copied()
            .filter(|child| kept(*child))
            .collect::<Vec<_>>();
        let pane_id = &agent(frame.node).pane_id;
        let is_collapsed = filter.is_none() && !children.is_empty() && collapsed.contains(pane_id);
        let mut shape = WorkspaceEntry::flat(entries.len());
        shape.indented = frame.depth > 0;
        shape.last_child = frame.last_child;
        shape.depth = frame.depth;
        shape.guides = frame.guides;
        shape.tree_toggle = (!children.is_empty()).then_some(is_collapsed);
        shape.dimmed = matches.as_ref().is_some_and(|matches| !matches[frame.node]);
        entries.push(AgentPanelEntry {
            pane_id: pane_id.clone(),
            shape,
            status: if is_collapsed {
                subtree_status(frame.node)
            } else {
                agent(frame.node).agent_status
            },
        });
        if is_collapsed {
            continue;
        }
        let child_guides = if frame.depth > 0 && !frame.last_child {
            frame.guides | (1 << (frame.depth - 1))
        } else {
            frame.guides
        };
        let child_depth = frame.depth.saturating_add(1).min(MAX_AGENT_DEPTH);
        let last = children.len().saturating_sub(1);
        for (position, child) in children.into_iter().enumerate().rev() {
            stack.push(Frame {
                node: child,
                depth: child_depth,
                guides: child_guides,
                last_child: position == last,
            });
        }
    }
    entries
}

impl ClientShellState {
    /// Agents panel inputs for this frame.
    pub(super) fn agent_panel_view(&self) -> AgentPanelView<'_> {
        AgentPanelView {
            mode: self.agent_panel_mode,
            search: self
                .agent_search
                .as_ref()
                .filter(|_| self.agent_search_visible()),
            collapsed: &self.agent_tree_collapsed,
            cache: &self.agent_panel_cache,
            snapshot_epoch: self.snapshot_epoch,
        }
    }

    /// Rebuilds the cached agents panel entries when an input changed.
    pub(super) fn refresh_agent_panel(&mut self) {
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let sort = self.config.agent_panel_sort;
        let view = self.agent_panel_view();
        let key = view.key(snapshot, sort);
        if self
            .agent_panel_cache
            .layout
            .as_ref()
            .is_some_and(|(cached, _)| *cached == key)
        {
            return;
        }
        let entries = agent_panel_entries(
            snapshot,
            key.mode,
            sort,
            key.filter.as_deref(),
            &self.agent_tree_collapsed,
        );
        self.agent_panel_cache.layout = Some((key, entries));
        #[cfg(test)]
        {
            self.agent_panel_cache.computations += 1;
        }
    }

    pub(super) fn toggle_agent_panel_mode(&mut self, outcome: &mut ClientShellInput) {
        self.agent_panel_mode = self.agent_panel_mode.toggled();
        self.agent_panel_mode_manual = true;
        self.agent_scroll = 0;
        outcome.repaint = true;
        self.persist_chrome_preferences(outcome);
    }

    /// Collapses or expands the tree row of `pane_id`.
    pub(super) fn toggle_agent_tree_row(&mut self, pane_id: &str, outcome: &mut ClientShellInput) {
        if !self.agent_tree_collapsed.remove(pane_id) {
            self.agent_tree_collapsed.insert(pane_id.to_owned());
        }
        outcome.repaint = true;
    }

    /// Whether an open agent search would be drawn: only the expanded
    /// single-machine desktop sidebar in navigate mode shows it.
    pub(super) fn agent_search_visible(&self) -> bool {
        self.mode == ClientShellMode::Navigate
            && !self.sidebar_collapsed
            && !self.mobile_layout_active()
            && self.endpoints.len() <= 1
    }

    /// Closes an agent search that can no longer be seen.
    pub(super) fn close_hidden_agent_search(&mut self) {
        if self.agent_search.is_some() && !self.agent_search_visible() {
            self.agent_search = None;
        }
    }

    pub(super) fn open_agent_search(&mut self, outcome: &mut ClientShellInput) {
        if self.sidebar_collapsed || self.mobile_layout_active() || self.endpoints.len() > 1 {
            return;
        }
        if self.mode != ClientShellMode::Navigate {
            self.pending_workspace_highlight = None;
            self.mode = ClientShellMode::Navigate;
            self.navigate_workspace_id = self.focused_navigation_target();
            self.reveal_navigation_workspace = true;
        }
        self.space_search = None;
        self.agent_search = Some(AgentSearch {
            query: TextEditor::default(),
            selected: None,
        });
        self.select_first_agent_match();
        outcome.repaint = true;
    }

    /// Rows a search selection can land on: visible matches, not dimmed
    /// ancestors.
    fn agent_search_targets(&self) -> Vec<String> {
        let Some(snapshot) = self.snapshot.as_deref() else {
            return Vec::new();
        };
        self.agent_panel_view()
            .entries(snapshot, self.config.agent_panel_sort)
            .iter()
            .filter(|entry| !entry.shape.dimmed)
            .map(|entry| entry.pane_id.clone())
            .collect()
    }

    fn select_first_agent_match(&mut self) {
        let first = self.agent_search_targets().into_iter().next();
        if let Some(search) = self.agent_search.as_mut() {
            search.selected = first;
        }
    }

    fn move_agent_search_selection(&mut self, delta: isize) {
        let targets = self.agent_search_targets();
        let Some(search) = self.agent_search.as_mut() else {
            return;
        };
        if targets.is_empty() {
            search.selected = None;
            return;
        }
        let current = search
            .selected
            .as_ref()
            .and_then(|selected| targets.iter().position(|pane_id| pane_id == selected));
        let next = match current {
            Some(current) => current.saturating_add_signed(delta).min(targets.len() - 1),
            None => 0,
        };
        search.selected = Some(targets[next].clone());
    }

    /// Handles a key while agent search is open. Returns true when consumed.
    pub(super) fn route_agent_search_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) -> bool {
        self.close_hidden_agent_search();
        if self.agent_search.is_none() || self.config.keybinds.matches_prefix(key) {
            return false;
        }
        let (code, modifiers) = crate::config::normalize_key_combo((key.code, key.modifiers));
        if code == KeyCode::Esc || super::input::is_ctrl_bracket_key(key) {
            self.agent_search = None;
            outcome.repaint = true;
            return true;
        }
        if code == KeyCode::Enter && modifiers.is_empty() {
            let selected = self.agent_search.take().and_then(|search| search.selected);
            if let Some(pane_id) = selected {
                self.mode = self.copy_or_terminal_mode();
                self.navigate_workspace_id = None;
                self.push_endpoint_method(
                    crate::api::schema::Method::PaneFocus(crate::api::schema::PaneTarget {
                        pane_id,
                    }),
                    outcome,
                );
            }
            outcome.repaint = true;
            return true;
        }
        if modifiers.is_empty() && matches!(code, KeyCode::Up | KeyCode::Down) {
            self.move_agent_search_selection(if code == KeyCode::Up { -1 } else { 1 });
            outcome.repaint = true;
            return true;
        }
        let Some(search) = self.agent_search.as_mut() else {
            return false;
        };
        // Keys the editor does not take are swallowed so they cannot reach
        // navigate bindings while search is open.
        let Some(content_changed) = search.query.handle_key(key) else {
            return true;
        };
        if content_changed {
            self.agent_scroll = 0;
            self.select_first_agent_match();
        }
        outcome.repaint = true;
        true
    }
}
