use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::space_search::space_matches;
use super::state::WorkspaceEntry;
use crate::api::schema::AgentStatus;
use crate::protocol::ClientShellSnapshot;

/// Deepest nesting level the tree renders; deeper workspaces share this depth.
const MAX_TREE_DEPTH: u8 = 31;

/// How the space list presents workspaces: flat in snapshot order, or nested
/// under their parent workspaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SpaceListMode {
    #[default]
    List,
    Tree,
}

impl SpaceListMode {
    pub(super) fn toggled(self) -> Self {
        match self {
            Self::List => Self::Tree,
            Self::Tree => Self::List,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Tree => "tree",
        }
    }
}

/// Inputs that decide which workspace rows the space list shows and in which
/// order.
pub(super) struct SpaceListView<'a> {
    pub(super) mode: SpaceListMode,
    pub(super) collapsed_groups: &'a HashSet<String>,
    /// Lowercased search text; `None` shows every row.
    pub(super) filter: Option<&'a str>,
}

impl<'a> SpaceListView<'a> {
    pub(super) fn new(mode: SpaceListMode, collapsed_groups: &'a HashSet<String>) -> Self {
        Self {
            mode,
            collapsed_groups,
            filter: None,
        }
    }

    pub(super) fn with_filter(mut self, filter: Option<&'a str>) -> Self {
        self.filter = filter;
        self
    }
}

/// While a filter is active, collapsed groups open so every match is reachable.
static NO_COLLAPSED_GROUPS: std::sync::LazyLock<HashSet<String>> =
    std::sync::LazyLock::new(HashSet::new);

pub(super) fn space_entries(
    snapshot: &ClientShellSnapshot,
    view: &SpaceListView<'_>,
) -> Vec<WorkspaceEntry> {
    match (view.mode, view.filter) {
        (SpaceListMode::List, None) => {
            super::render::workspace_entries(snapshot, view.collapsed_groups)
        }
        (SpaceListMode::List, Some(filter)) => {
            super::render::workspace_entries(snapshot, &NO_COLLAPSED_GROUPS)
                .into_iter()
                .filter(|entry| {
                    snapshot
                        .workspaces
                        .get(entry.index)
                        .is_some_and(|workspace| {
                            space_matches(workspace, entry.worktree_child, filter)
                        })
                })
                .collect()
        }
        (SpaceListMode::Tree, filter) => tree_entries(snapshot, view.collapsed_groups, filter),
    }
}

pub(super) fn tree_collapse_key(workspace_id: &str) -> String {
    format!("tree:{workspace_id}")
}

#[cfg(test)]
pub(super) fn displayed_space_status(
    snapshot: &ClientShellSnapshot,
    entry: &WorkspaceEntry,
    view: &SpaceListView<'_>,
) -> AgentStatus {
    displayed_space_statuses(snapshot, std::slice::from_ref(entry), view)[0]
}

/// Status shown on each entry's row. A collapsed tree parent shows the most
/// urgent status in its subtree; the tree links are built at most once.
pub(super) fn displayed_space_statuses(
    snapshot: &ClientShellSnapshot,
    entries: &[WorkspaceEntry],
    view: &SpaceListView<'_>,
) -> Vec<AgentStatus> {
    let mut children = None;
    entries
        .iter()
        .map(|entry| {
            let Some(workspace) = snapshot.workspaces.get(entry.index) else {
                return AgentStatus::Unknown;
            };
            match view.mode {
                SpaceListMode::List => super::render::sidebar::displayed_workspace_status(
                    snapshot,
                    workspace,
                    if view.filter.is_some() {
                        &NO_COLLAPSED_GROUPS
                    } else {
                        view.collapsed_groups
                    },
                ),
                SpaceListMode::Tree if entry.tree_toggle == Some(true) => {
                    let children: &Vec<Vec<usize>> =
                        children.get_or_insert_with(|| TreeLinks::new(snapshot).children);
                    let mut visited = HashSet::from([entry.index]);
                    let mut pending = vec![entry.index];
                    let mut status = workspace.agent_status;
                    while let Some(node) = pending.pop() {
                        for &child in &children[node] {
                            if visited.insert(child) {
                                let candidate = snapshot.workspaces[child].agent_status;
                                if super::status_priority(candidate)
                                    > super::status_priority(status)
                                {
                                    status = candidate;
                                }
                                pending.push(child);
                            }
                        }
                    }
                    status
                }
                SpaceListMode::Tree => workspace.agent_status,
            }
        })
        .collect()
}

/// Connector text drawn before a nested workspace row. Root rows get none.
pub(super) fn tree_prefix(entry: &WorkspaceEntry, row_index: usize) -> String {
    if entry.depth == 0 {
        return String::new();
    }
    // One leading cell puts each connector directly under its parent's status
    // dot (roots draw the dot at column 1); every level is 3 cells wide.
    let mut prefix = String::from(" ");
    for level in 0..u32::from(entry.depth - 1) {
        prefix.push_str(if entry.guides & (1 << level) != 0 {
            "│  "
        } else {
            "   "
        });
    }
    prefix.push_str(match (row_index == 0, entry.last_child) {
        (true, true) => "└─ ",
        (true, false) => "├─ ",
        (false, true) => "   ",
        (false, false) => "│  ",
    });
    prefix
}

/// Copy of `entry` whose guides are drawn at most `max_depth` levels deep, so
/// a deep entry still leaves its label room in a narrow list. A nested entry
/// keeps at least one level. Guides of the hidden levels fold into the
/// deepest drawn guide column.
pub(super) fn with_drawn_depth(entry: &WorkspaceEntry, max_depth: u8) -> WorkspaceEntry {
    let depth = max_depth.max(1);
    if entry.depth <= depth {
        return *entry;
    }
    let mut capped = *entry;
    capped.depth = depth;
    capped.guides = if depth == 1 {
        0
    } else {
        let deepest = u32::from(depth - 2);
        let kept = entry.guides & ((1u32 << deepest) - 1);
        if entry.guides >> deepest != 0 {
            kept | (1 << deepest)
        } else {
            kept
        }
    };
    capped
}

struct TreeLinks {
    /// Children of each snapshot index, in snapshot order, so reordering the
    /// snapshot reorders siblings.
    children: Vec<Vec<usize>>,
    parent: Vec<Option<usize>>,
    is_root: Vec<bool>,
}

impl TreeLinks {
    fn new(snapshot: &ClientShellSnapshot) -> Self {
        let count = snapshot.workspaces.len();
        let index_of = snapshot
            .workspaces
            .iter()
            .enumerate()
            .map(|(index, workspace)| (workspace.workspace_id.as_str(), index))
            .collect::<HashMap<_, _>>();
        let mut children = vec![Vec::new(); count];
        let mut parents = vec![None; count];
        let mut is_root = vec![true; count];
        for (index, workspace) in snapshot.workspaces.iter().enumerate() {
            let parent = snapshot
                .workspace_parents
                .get(&workspace.workspace_id)
                .and_then(|parent_id| index_of.get(parent_id.as_str()).copied())
                .filter(|parent| *parent != index);
            if let Some(parent) = parent {
                children[parent].push(index);
                parents[index] = Some(parent);
                is_root[index] = false;
            }
        }
        Self {
            children,
            parent: parents,
            is_root,
        }
    }
}

/// Snapshot indices of the workspaces that share `workspace_id`'s tree parent
/// (roots share none), in snapshot order, the workspace itself included.
pub(super) fn tree_siblings(snapshot: &ClientShellSnapshot, workspace_id: &str) -> Vec<usize> {
    let links = TreeLinks::new(snapshot);
    let Some(source) = snapshot
        .workspaces
        .iter()
        .position(|workspace| workspace.workspace_id == workspace_id)
    else {
        return Vec::new();
    };
    match links.parent[source] {
        Some(parent) => links.children[parent].clone(),
        None => (0..snapshot.workspaces.len())
            .filter(|index| links.parent[*index].is_none())
            .collect(),
    }
}

/// Whether `index` sits in the subtree under `ancestor` (itself excluded).
pub(super) fn tree_is_descendant(
    snapshot: &ClientShellSnapshot,
    index: usize,
    ancestor: usize,
) -> bool {
    let links = TreeLinks::new(snapshot);
    let mut node = links.parent.get(index).copied().flatten();
    let mut steps = 0;
    while let Some(current) = node {
        if current == ancestor {
            return true;
        }
        steps += 1;
        if steps > snapshot.workspaces.len() {
            return false;
        }
        node = links.parent[current];
    }
    false
}

fn tree_entries(
    snapshot: &ClientShellSnapshot,
    collapsed_groups: &HashSet<String>,
    filter: Option<&str>,
) -> Vec<WorkspaceEntry> {
    struct Frame {
        index: usize,
        depth: u8,
        guides: u32,
        last_child: bool,
        hidden: bool,
    }

    let links = TreeLinks::new(snapshot);
    let count = snapshot.workspaces.len();
    let matches = filter.map(|filter| {
        snapshot
            .workspaces
            .iter()
            .map(|workspace| space_matches(workspace, false, filter))
            .collect::<Vec<_>>()
    });
    // With a filter, show matches plus every ancestor so the path stays visible.
    let keep = matches.as_ref().map(|matches| {
        let mut keep = matches.clone();
        for index in (0..count).filter(|index| matches[*index]) {
            let mut node = links.parent[index];
            while let Some(ancestor) = node.filter(|ancestor| !keep[*ancestor]) {
                keep[ancestor] = true;
                node = links.parent[ancestor];
            }
        }
        keep
    });
    let kept = |index: usize| keep.as_ref().is_none_or(|keep| keep[index]);
    let mut visited = vec![false; count];
    let mut entries = Vec::with_capacity(count);
    // Regular roots first; then any workspace left unreached sits on a stale
    // parent cycle and becomes a root itself.
    let roots = (0..count)
        .filter(|index| links.is_root[*index])
        .chain(0..count)
        .filter(|index| kept(*index))
        .collect::<Vec<_>>();
    for root in roots {
        if visited[root] {
            continue;
        }
        let mut stack = vec![Frame {
            index: root,
            depth: 0,
            guides: 0,
            last_child: false,
            hidden: false,
        }];
        while let Some(frame) = stack.pop() {
            if visited[frame.index] {
                continue;
            }
            visited[frame.index] = true;
            let children = links.children[frame.index]
                .iter()
                .copied()
                .filter(|child| !visited[*child] && kept(*child))
                .collect::<Vec<_>>();
            let collapsed = filter.is_none()
                && collapsed_groups.contains(&tree_collapse_key(
                    &snapshot.workspaces[frame.index].workspace_id,
                ));
            if !frame.hidden {
                entries.push(WorkspaceEntry {
                    index: frame.index,
                    indented: frame.depth > 0,
                    last_child: frame.last_child,
                    depth: frame.depth,
                    guides: frame.guides,
                    worktree_child: false,
                    tree_toggle: (!children.is_empty()).then_some(collapsed),
                    dimmed: matches
                        .as_ref()
                        .is_some_and(|matches| !matches[frame.index]),
                });
            }
            let child_guides = if frame.depth > 0 && !frame.last_child {
                frame.guides | (1 << (frame.depth - 1))
            } else {
                frame.guides
            };
            let child_depth = frame.depth.saturating_add(1).min(MAX_TREE_DEPTH);
            let last = children.len().saturating_sub(1);
            for (position, child) in children.into_iter().enumerate().rev() {
                stack.push(Frame {
                    index: child,
                    depth: child_depth,
                    guides: child_guides,
                    last_child: position == last,
                    hidden: frame.hidden || collapsed,
                });
            }
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ClientShellWorktree;

    fn tree_snapshot(order: &[usize], parents: &[(usize, usize)]) -> ClientShellSnapshot {
        let mut snapshot = super::super::tests::snapshot();
        let template = snapshot.workspaces[0].clone();
        snapshot.workspaces = order
            .iter()
            .map(|number| {
                let mut workspace = template.clone();
                workspace.workspace_id = format!("w{number}");
                workspace.number = *number;
                workspace.label = format!("space-{number}");
                workspace.focused = false;
                workspace.agent_status = AgentStatus::Idle;
                workspace
            })
            .collect();
        snapshot.workspace_parents = parents
            .iter()
            .map(|(child, parent)| (format!("w{child}"), format!("w{parent}")))
            .collect();
        snapshot
    }

    fn tree(snapshot: &ClientShellSnapshot, collapsed: &HashSet<String>) -> Vec<WorkspaceEntry> {
        space_entries(
            snapshot,
            &SpaceListView::new(SpaceListMode::Tree, collapsed),
        )
    }

    fn ids(snapshot: &ClientShellSnapshot, entries: &[WorkspaceEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| snapshot.workspaces[entry.index].workspace_id.clone())
            .collect()
    }

    fn filtered(
        snapshot: &ClientShellSnapshot,
        mode: SpaceListMode,
        collapsed: &HashSet<String>,
        filter: &str,
    ) -> Vec<WorkspaceEntry> {
        space_entries(
            snapshot,
            &SpaceListView::new(mode, collapsed).with_filter(Some(filter)),
        )
    }

    #[test]
    fn filter_list_mode_hides_non_matching_rows_by_label_or_id() {
        let mut snapshot = tree_snapshot(&[1, 2, 3], &[]);
        snapshot.workspaces[2].label = "orch-wave".into();
        let collapsed = HashSet::new();
        let by_id = filtered(&snapshot, SpaceListMode::List, &collapsed, "w2");
        assert_eq!(ids(&snapshot, &by_id), ["w2"]);
        let by_label = filtered(&snapshot, SpaceListMode::List, &collapsed, "orch");
        assert_eq!(ids(&snapshot, &by_label), ["w3"]);
        assert!(by_label.iter().all(|entry| !entry.dimmed));
        let none = filtered(&snapshot, SpaceListMode::List, &collapsed, "zzz");
        assert!(none.is_empty());
    }

    #[test]
    fn filter_tree_mode_keeps_dimmed_ancestors_and_forces_collapsed_open() {
        let snapshot = tree_snapshot(&[1, 2, 3, 4, 5], &[(2, 1), (3, 2), (5, 1)]);
        let collapsed = HashSet::from([tree_collapse_key("w1"), tree_collapse_key("w2")]);
        let entries = filtered(&snapshot, SpaceListMode::Tree, &collapsed, "space-3");
        assert_eq!(ids(&snapshot, &entries), ["w1", "w2", "w3"]);
        assert_eq!(
            entries.iter().map(|entry| entry.dimmed).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert_eq!(entries[0].tree_toggle, Some(false));
        assert_eq!(entries[1].tree_toggle, Some(false));
        assert!(entries[1].last_child, "w5 is filtered out, so w2 is last");
        let both = filtered(&snapshot, SpaceListMode::Tree, &collapsed, "space-5");
        assert_eq!(ids(&snapshot, &both), ["w1", "w5"]);
        assert_eq!(
            tree(&snapshot, &collapsed).len(),
            2,
            "collapse still applies without a filter"
        );
    }

    #[test]
    fn toggles_and_labels() {
        assert_eq!(SpaceListMode::default(), SpaceListMode::List);
        assert_eq!(SpaceListMode::List.toggled(), SpaceListMode::Tree);
        assert_eq!(SpaceListMode::Tree.toggled(), SpaceListMode::List);
        assert_eq!(SpaceListMode::List.label(), "list");
        assert_eq!(SpaceListMode::Tree.label(), "tree");
    }

    #[test]
    fn tree_lists_orphans_and_parentless_as_roots_in_snapshot_order() {
        let snapshot = tree_snapshot(&[3, 1, 2], &[(2, 9)]);
        let entries = tree(&snapshot, &HashSet::new());
        assert_eq!(ids(&snapshot, &entries), ["w3", "w1", "w2"]);
        assert!(entries
            .iter()
            .all(|entry| entry.depth == 0 && !entry.indented && entry.tree_toggle.is_none()));
    }

    #[test]
    fn tree_nests_children_recursively_in_snapshot_order() {
        let snapshot = tree_snapshot(&[1, 3, 2, 5], &[(5, 1), (2, 1), (3, 2)]);
        let entries = tree(&snapshot, &HashSet::new());
        assert_eq!(ids(&snapshot, &entries), ["w1", "w2", "w3", "w5"]);
        assert_eq!(
            entries.iter().map(|entry| entry.depth).collect::<Vec<_>>(),
            [0, 1, 2, 1]
        );
        assert_eq!(entries[0].tree_toggle, Some(false));
        assert_eq!(entries[1].tree_toggle, Some(false));
        assert_eq!(entries[2].tree_toggle, None);
        assert!(!entries[1].last_child);
        assert!(entries[2].last_child);
        assert_eq!(entries[2].guides & 1, 1);
        assert!(entries[3].last_child);
        assert_eq!(entries[3].guides, 0);
        assert!(entries.iter().all(|entry| !entry.worktree_child));
    }

    #[test]
    fn tree_orders_siblings_by_snapshot_position_not_number() {
        // A reordered child keeps its new place: w5 was moved before w2.
        let snapshot = tree_snapshot(&[1, 5, 2], &[(5, 1), (2, 1)]);
        let entries = tree(&snapshot, &HashSet::new());
        assert_eq!(ids(&snapshot, &entries), ["w1", "w5", "w2"]);
    }

    #[test]
    fn tree_collapse_hides_descendants_and_aggregates_status() {
        let mut snapshot = tree_snapshot(&[1, 2, 3, 4], &[(2, 1), (3, 2)]);
        snapshot.workspaces[2].agent_status = AgentStatus::Blocked;
        let collapsed = HashSet::from([tree_collapse_key("w1")]);
        let entries = tree(&snapshot, &collapsed);
        assert_eq!(ids(&snapshot, &entries), ["w1", "w4"]);
        assert_eq!(entries[0].tree_toggle, Some(true));
        let view = SpaceListView::new(SpaceListMode::Tree, &collapsed);
        assert_eq!(
            displayed_space_status(&snapshot, &entries[0], &view),
            AgentStatus::Blocked
        );
        assert_eq!(
            displayed_space_status(&snapshot, &entries[1], &view),
            AgentStatus::Idle
        );

        let expanded = HashSet::new();
        let view = SpaceListView::new(SpaceListMode::Tree, &expanded);
        let entries = tree(&snapshot, &expanded);
        assert_eq!(ids(&snapshot, &entries), ["w1", "w2", "w3", "w4"]);
        assert_eq!(
            displayed_space_status(&snapshot, &entries[0], &view),
            AgentStatus::Idle
        );
    }

    #[test]
    fn tree_tolerates_parent_cycles_and_self_parent() {
        let snapshot = tree_snapshot(&[1, 2, 3, 4], &[(1, 2), (2, 1), (3, 3), (4, 1)]);
        let entries = tree(&snapshot, &HashSet::new());
        let mut seen = ids(&snapshot, &entries);
        assert_eq!(seen.len(), 4);
        seen.sort();
        assert_eq!(seen, ["w1", "w2", "w3", "w4"]);
        let collapsed = HashSet::from([tree_collapse_key("w1"), tree_collapse_key("w2")]);
        let entries = tree(&snapshot, &collapsed);
        assert!(!entries.is_empty());
        let view = SpaceListView::new(SpaceListMode::Tree, &collapsed);
        for entry in &entries {
            displayed_space_status(&snapshot, entry, &view);
        }
    }

    #[test]
    fn deep_tree_clamps_guides_without_panic() {
        let order = (1..=40).collect::<Vec<_>>();
        let parents = (2..=40).map(|child| (child, child - 1)).collect::<Vec<_>>();
        let snapshot = tree_snapshot(&order, &parents);
        let entries = tree(&snapshot, &HashSet::new());
        assert_eq!(entries.len(), 40);
        assert_eq!(entries.last().map(|entry| entry.depth), Some(31));
        for entry in &entries {
            tree_prefix(entry, 0);
            tree_prefix(entry, 1);
        }
    }

    #[test]
    fn drawn_depth_folds_hidden_guides_into_last_column() {
        let mut entry = WorkspaceEntry::flat(0);
        entry.indented = true;
        entry.depth = 10;
        entry.guides = 1 << 6;
        let capped = with_drawn_depth(&entry, 3);
        assert_eq!(capped.depth, 3);
        assert_eq!(capped.guides, 1 << 1);
        assert_eq!(tree_prefix(&capped, 0), "    │  ├─ ");
        entry.guides = 1;
        assert_eq!(with_drawn_depth(&entry, 3).guides, 1);
        assert_eq!(with_drawn_depth(&entry, 0).depth, 1);
        assert_eq!(with_drawn_depth(&entry, 0).guides, 0);
        assert_eq!(with_drawn_depth(&entry, 12).depth, 10);
    }

    #[test]
    fn list_mode_matches_legacy_workspace_entries() {
        let mut snapshot = tree_snapshot(&[1, 2, 3, 4], &[(4, 1)]);
        for (index, linked) in [(0, false), (1, true), (3, true)] {
            snapshot.workspaces[index].worktree = Some(ClientShellWorktree {
                key: "repo".into(),
                label: "repo".into(),
                is_linked_worktree: linked,
            });
        }
        let collapsed = HashSet::new();
        let legacy = super::super::render::workspace_entries(&snapshot, &collapsed);
        let entries = space_entries(
            &snapshot,
            &SpaceListView::new(SpaceListMode::List, &collapsed),
        );
        let shape = |entries: &[WorkspaceEntry]| {
            entries
                .iter()
                .map(|entry| (entry.index, entry.indented, entry.last_child))
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(&entries), shape(&legacy));
        assert_eq!(
            shape(&entries),
            [
                (0, false, false),
                (1, true, false),
                (3, true, true),
                (2, false, false)
            ]
        );
        for entry in &entries {
            assert_eq!(entry.worktree_child, entry.indented);
            assert_eq!(entry.depth, u8::from(entry.indented));
            assert_eq!(entry.guides, 0);
            assert_eq!(entry.tree_toggle, None);
        }
    }

    #[test]
    fn tree_prefix_puts_connectors_under_parent_dot() {
        let mut entry = WorkspaceEntry::flat(0);
        entry.indented = true;
        entry.depth = 1;
        assert_eq!(tree_prefix(&entry, 0), " ├─ ");
        assert_eq!(tree_prefix(&entry, 1), " │  ");
        entry.last_child = true;
        assert_eq!(tree_prefix(&entry, 0), " └─ ");
        assert_eq!(tree_prefix(&entry, 1), "    ");
        assert_eq!(tree_prefix(&WorkspaceEntry::flat(0), 0), "");
    }

    #[test]
    fn tree_prefix_draws_nested_guides() {
        let mut entry = WorkspaceEntry::flat(0);
        entry.indented = true;
        entry.depth = 2;
        entry.guides = 1;
        entry.last_child = true;
        assert_eq!(tree_prefix(&entry, 0), " │  └─ ");
        assert_eq!(tree_prefix(&entry, 1), " │     ");
        entry.guides = 0;
        assert_eq!(tree_prefix(&entry, 0), "    └─ ");
    }
}
