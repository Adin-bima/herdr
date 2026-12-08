//! Merging one tab into another tab of the same space.
//!
//! The server moves one pane per `pane.move`. To keep the source tab's layout,
//! the client rebuilds the source BSP tree from `pane.layout` and replays it as
//! an ordered list of moves: the first pane splits right of the target tab's
//! focused pane, then every split is recreated by splitting the first pane of
//! its first child, which reproduces directions and ratios exactly.

use super::*;
use crate::api::schema::{PaneLayoutSnapshot, SplitDirection};

/// One `pane.move` into the target tab.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TabMergeStep {
    pub(crate) pane_id: String,
    /// Pane to split. `None` means the target tab's focused pane.
    pub(crate) target_pane_id: Option<String>,
    pub(crate) split: SplitDirection,
    pub(crate) ratio: Option<f32>,
}

enum LayoutNode {
    Pane(String),
    Split {
        direction: SplitDirection,
        ratio: f32,
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
    },
}

impl LayoutNode {
    fn first_pane(&self) -> &str {
        match self {
            Self::Pane(pane_id) => pane_id,
            Self::Split { first, .. } => first.first_pane(),
        }
    }
}

/// Moves that rebuild `layout` as one block right of the target's focused pane.
/// Returns `None` when the snapshot's splits and panes do not form one tree.
pub(crate) fn tab_merge_steps(layout: &PaneLayoutSnapshot) -> Option<Vec<TabMergeStep>> {
    let splits = layout
        .splits
        .iter()
        .map(|split| {
            Some((
                split_path(&split.id)?,
                (split.direction.clone(), split.ratio),
            ))
        })
        .collect::<Option<std::collections::HashMap<_, _>>>()?;
    let mut panes = layout.panes.iter().map(|pane| pane.pane_id.clone());
    let tree = build_tree(&mut String::new(), &splits, &mut panes)?;
    if panes.next().is_some() {
        return None;
    }
    let mut steps = vec![TabMergeStep {
        pane_id: tree.first_pane().to_owned(),
        target_pane_id: None,
        split: SplitDirection::Right,
        ratio: None,
    }];
    expand(&tree, &mut steps);
    Some(steps)
}

/// Path of a split id such as `split_3_01` (`0` first child, `1` second).
fn split_path(id: &str) -> Option<String> {
    let rest = id.strip_prefix("split_")?;
    let (_, path) = rest.split_once('_')?;
    if path == "root" {
        return Some(String::new());
    }
    path.chars()
        .all(|c| c == '0' || c == '1')
        .then(|| path.to_owned())
}

fn build_tree(
    path: &mut String,
    splits: &std::collections::HashMap<String, (SplitDirection, f32)>,
    panes: &mut impl Iterator<Item = String>,
) -> Option<LayoutNode> {
    let Some((direction, ratio)) = splits.get(path.as_str()).cloned() else {
        return panes.next().map(LayoutNode::Pane);
    };
    path.push('0');
    let first = build_tree(path, splits, panes);
    path.pop();
    path.push('1');
    let second = build_tree(path, splits, panes);
    path.pop();
    Some(LayoutNode::Split {
        direction,
        ratio,
        first: Box::new(first?),
        second: Box::new(second?),
    })
}

fn expand(node: &LayoutNode, steps: &mut Vec<TabMergeStep>) {
    let LayoutNode::Split {
        direction,
        ratio,
        first,
        second,
    } = node
    else {
        return;
    };
    steps.push(TabMergeStep {
        pane_id: second.first_pane().to_owned(),
        target_pane_id: Some(first.first_pane().to_owned()),
        split: direction.clone(),
        ratio: Some(*ratio),
    });
    expand(first, steps);
    expand(second, steps);
}

/// Display name of a tab in merge menus and notices.
pub(super) fn tab_merge_label(tab: &crate::protocol::ClientShellTab) -> String {
    if tab.label == tab.number.to_string() {
        format!("Tab {}", tab.number)
    } else {
        format!("{}: {}", tab.number, tab.label)
    }
}

/// Other tabs of `tab_id`'s space, as (tab id, menu label), in tab order.
pub(super) fn tab_merge_targets(
    snapshot: &crate::protocol::ClientShellSnapshot,
    tab_id: &str,
) -> Vec<(String, String)> {
    let Some(workspace_id) = snapshot
        .tabs
        .iter()
        .find(|tab| tab.tab_id == tab_id)
        .map(|tab| tab.workspace_id.as_str())
    else {
        return Vec::new();
    };
    snapshot
        .tabs
        .iter()
        .filter(|tab| tab.workspace_id == workspace_id && tab.tab_id != tab_id)
        .map(|tab| (tab.tab_id.clone(), tab_merge_label(tab)))
        .collect()
}

/// A merge in flight: the moves still to send and what already moved.
#[derive(Debug)]
pub(super) struct TabMerge {
    source_label: String,
    target_tab_id: String,
    target_label: String,
    focus_pane_id: Option<String>,
    steps: std::collections::VecDeque<TabMergeStep>,
    moved: usize,
    renamed: std::collections::HashMap<String, String>,
}

impl TabMerge {
    fn resolve(&self, pane_id: String) -> String {
        self.renamed.get(&pane_id).cloned().unwrap_or(pane_id)
    }
}

impl ClientShellState {
    /// Start moving every pane of `source_tab_id` into `target_tab_id`.
    pub(super) fn begin_tab_merge(
        &mut self,
        source_tab_id: &str,
        target_tab_id: &str,
        outcome: &mut ClientShellInput,
    ) {
        use crate::api::schema::{Method, PaneLayoutParams, PaneZoomMode, PaneZoomParams};

        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let tab = |tab_id: &str| snapshot.tabs.iter().find(|tab| tab.tab_id == tab_id);
        let pane_in = |tab_id: &str| {
            snapshot
                .panes
                .iter()
                .find(|pane| pane.tab_id == tab_id)
                .map(|pane| pane.pane_id.clone())
        };
        let (Some(source), Some(target)) = (tab(source_tab_id), tab(target_tab_id)) else {
            return;
        };
        if source.tab_id == target.tab_id || source.workspace_id != target.workspace_id {
            return;
        }
        let Some(source_pane_id) = pane_in(source_tab_id) else {
            return;
        };
        let unzoom = [source, target]
            .into_iter()
            .filter(|tab| tab.zoomed)
            .filter_map(|tab| pane_in(&tab.tab_id))
            .collect::<Vec<_>>();
        let merge = TabMerge {
            source_label: tab_merge_label(source),
            target_tab_id: target.tab_id.clone(),
            target_label: tab_merge_label(target),
            focus_pane_id: None,
            steps: Default::default(),
            moved: 0,
            renamed: Default::default(),
        };
        for pane_id in unzoom {
            self.push_endpoint_method(
                Method::PaneZoom(PaneZoomParams {
                    pane_id: Some(pane_id),
                    mode: PaneZoomMode::Off,
                }),
                outcome,
            );
        }
        self.push_endpoint_method_with_kind(
            Method::PaneLayout(PaneLayoutParams {
                pane_id: Some(source_pane_id),
            }),
            PendingEndpointKind::TabMergeLayout(Box::new(merge)),
            outcome,
        );
    }

    /// Open the merge picker for the focused tab, below its tab bar entry.
    pub(super) fn open_focused_tab_merge_picker(&mut self) {
        let Some(tab_id) = self
            .snapshot
            .as_deref()
            .and_then(|snapshot| snapshot.focused_tab_id.clone())
        else {
            return;
        };
        let (x, y) = self
            .hits
            .tabs
            .iter()
            .find(|(_, hit_tab_id)| *hit_tab_id == tab_id)
            .map(|(rect, _)| (rect.x, rect.y.saturating_add(1)))
            .unwrap_or((0, 1));
        self.open_tab_merge_picker(tab_id, x, y);
    }

    /// Continue or stop a merge after one of its requests answered.
    pub(super) fn handle_tab_merge_result(
        &mut self,
        kind: PendingEndpointKind,
        result: Result<crate::api::schema::ResponseResult, ClientShellEndpointError>,
        outcome: &mut ClientShellInput,
    ) -> bool {
        use crate::api::schema::{PaneMoveReason, ResponseResult};

        match kind {
            PendingEndpointKind::TabMergeLayout(mut merge) => match result {
                Ok(ResponseResult::PaneLayout { layout }) => match tab_merge_steps(&layout) {
                    Some(steps) => {
                        merge.focus_pane_id = Some(layout.focused_pane_id);
                        merge.steps = steps.into();
                        self.send_next_tab_merge_move(merge, outcome)
                    }
                    None => self.stop_tab_merge(&merge, "its layout could not be read"),
                },
                Ok(_) => self.stop_tab_merge(&merge, "unexpected server response"),
                Err(error) => self.stop_tab_merge(&merge, &error.message),
            },
            PendingEndpointKind::TabMergeMove(mut merge) => match result {
                Ok(ResponseResult::PaneMove { move_result }) if move_result.changed => {
                    merge.moved += 1;
                    merge
                        .renamed
                        .insert(move_result.previous_pane_id, move_result.pane.pane_id);
                    self.send_next_tab_merge_move(merge, outcome)
                }
                Ok(ResponseResult::PaneMove { move_result }) => {
                    let reason = match move_result.reason {
                        Some(PaneMoveReason::ZoomedTab) => "a tab is zoomed",
                        Some(PaneMoveReason::SameTab) => "the pane is already in that tab",
                        None => "the server did not move the pane",
                    };
                    self.stop_tab_merge(&merge, reason)
                }
                Ok(_) => self.stop_tab_merge(&merge, "unexpected server response"),
                Err(error) => self.stop_tab_merge(&merge, &error.message),
            },
            _ => false,
        }
    }

    fn send_next_tab_merge_move(
        &mut self,
        mut merge: Box<TabMerge>,
        outcome: &mut ClientShellInput,
    ) -> bool {
        use crate::api::schema::{Method, PaneMoveDestination, PaneMoveParams, PaneTarget};

        let Some(step) = merge.steps.pop_front() else {
            if let Some(pane_id) = merge.focus_pane_id.take() {
                let pane_id = merge.resolve(pane_id);
                self.push_endpoint_method(Method::PaneFocus(PaneTarget { pane_id }), outcome);
            }
            return true;
        };
        let method = Method::PaneMove(PaneMoveParams {
            pane_id: merge.resolve(step.pane_id),
            destination: PaneMoveDestination::Tab {
                tab_id: merge.target_tab_id.clone(),
                target_pane_id: step.target_pane_id.map(|pane_id| merge.resolve(pane_id)),
                split: step.split,
                ratio: step.ratio,
            },
            focus: true,
        });
        self.push_endpoint_method_with_kind(
            method,
            PendingEndpointKind::TabMergeMove(merge),
            outcome,
        );
        true
    }

    fn stop_tab_merge(&mut self, merge: &TabMerge, reason: &str) -> bool {
        let body = if merge.moved == 0 {
            format!(
                "Couldn't merge tab \"{}\" into \"{}\": {reason}",
                merge.source_label, merge.target_label
            )
        } else {
            format!(
                "Tab \"{}\" was only partly merged into \"{}\": {reason}",
                merge.source_label, merge.target_label
            )
        };
        self.push_endpoint_notice(
            ClientEndpointNoticeKind::Rejected,
            "tab_merge",
            "Merge stopped",
            body,
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::schema::{PaneLayoutPane, PaneLayoutRect, PaneLayoutSplit};

    fn rect() -> PaneLayoutRect {
        PaneLayoutRect {
            x: 0,
            y: 0,
            width: 80,
            height: 24,
        }
    }

    fn layout(panes: &[&str], splits: &[(&str, SplitDirection, f32)]) -> PaneLayoutSnapshot {
        PaneLayoutSnapshot {
            workspace_id: "ws_1".into(),
            tab_id: "tab_2".into(),
            zoomed: false,
            area: rect(),
            focused_pane_id: panes[0].into(),
            panes: panes
                .iter()
                .map(|pane_id| PaneLayoutPane {
                    pane_id: (*pane_id).into(),
                    focused: false,
                    rect: rect(),
                })
                .collect(),
            splits: splits
                .iter()
                .map(|(id, direction, ratio)| PaneLayoutSplit {
                    id: (*id).into(),
                    direction: direction.clone(),
                    ratio: *ratio,
                    rect: rect(),
                })
                .collect(),
        }
    }

    fn step(
        pane_id: &str,
        target: Option<&str>,
        split: SplitDirection,
        ratio: Option<f32>,
    ) -> TabMergeStep {
        TabMergeStep {
            pane_id: pane_id.into(),
            target_pane_id: target.map(Into::into),
            split,
            ratio,
        }
    }

    use SplitDirection::{Down, Right};

    #[test]
    fn tab_merge_steps_single_pane_moves_right_of_target_focus() {
        assert_eq!(
            tab_merge_steps(&layout(&["a"], &[])).unwrap(),
            vec![step("a", None, Right, None)]
        );
    }

    #[test]
    fn tab_merge_steps_right_split_keeps_ratio() {
        assert_eq!(
            tab_merge_steps(&layout(&["a", "b"], &[("split_0_root", Right, 0.3)])).unwrap(),
            vec![
                step("a", None, Right, None),
                step("b", Some("a"), Right, Some(0.3)),
            ]
        );
    }

    #[test]
    fn tab_merge_steps_nested_layout_recreated_in_order() {
        let snapshot = layout(
            &["a", "b", "c"],
            &[("split_0_root", Right, 0.5), ("split_1_1", Down, 0.7)],
        );
        assert_eq!(
            tab_merge_steps(&snapshot).unwrap(),
            vec![
                step("a", None, Right, None),
                step("b", Some("a"), Right, Some(0.5)),
                step("c", Some("b"), Down, Some(0.7)),
            ]
        );
    }

    #[test]
    fn tab_merge_steps_first_child_split() {
        let snapshot = layout(
            &["a", "b", "c"],
            &[("split_0_root", Down, 0.5), ("split_1_0", Right, 0.4)],
        );
        assert_eq!(
            tab_merge_steps(&snapshot).unwrap(),
            vec![
                step("a", None, Right, None),
                step("c", Some("a"), Down, Some(0.5)),
                step("b", Some("a"), Right, Some(0.4)),
            ]
        );
    }

    #[test]
    fn tab_merge_steps_inconsistent_layout_returns_none() {
        assert!(tab_merge_steps(&layout(&["a", "b"], &[])).is_none());
        assert!(tab_merge_steps(&layout(&["a"], &[("split_0_root", Right, 0.5)])).is_none());
    }
}
