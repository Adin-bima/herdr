//! Merging one tab into another tab of the same space.
//!
//! The server moves one pane per `pane.move`. To keep the source tab's layout,
//! the client rebuilds the source BSP tree from `pane.layout` and replays it as
//! an ordered list of moves: the first pane splits right of the target tab's
//! focused pane, then every split is recreated by splitting the first pane of
//! its first child, which reproduces directions and ratios exactly.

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
        .map(|split| Some((split_path(&split.id)?, (split.direction.clone(), split.ratio))))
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
