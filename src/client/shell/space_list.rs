use serde::{Deserialize, Serialize};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_and_labels() {
        assert_eq!(SpaceListMode::default(), SpaceListMode::List);
        assert_eq!(SpaceListMode::List.toggled(), SpaceListMode::Tree);
        assert_eq!(SpaceListMode::Tree.toggled(), SpaceListMode::List);
        assert_eq!(SpaceListMode::List.label(), "list");
        assert_eq!(SpaceListMode::Tree.label(), "tree");
    }
}
