//! Cached space list layout: entries, displayed statuses and wrapped label
//! rows per machine. Rebuilt only when a [`SpaceLayoutKey`] input changes, so
//! frames reuse the rows instead of rebuilding the tree and wrapping labels.

use std::borrow::Cow;
use std::hash::{Hash, Hasher};

use super::render::sidebar::workspace_rows;
use super::space_list::{
    displayed_space_statuses, space_entries, tree_prefix, with_drawn_depth, SpaceListMode,
    SpaceListView,
};
use super::*;
use crate::api::schema::AgentStatus;
use crate::ui::{display_width, ResolvedToken, ResolvedTokenKind};

/// Columns the sidebar keeps free right of a workspace row's tokens.
const ROW_RIGHT_MARGIN: usize = 2;
/// Rows after an entry's first row draw a prefix this much wider.
const LATER_ROW_EXTRA_PREFIX: usize = 2;
/// Columns a nested label keeps on every line: deeper tree guides are folded
/// before they squeeze the label below this.
pub(super) const MIN_LABEL_WIDTH: usize = 8;
/// Columns each tree level adds to a row prefix.
const TREE_LEVEL_WIDTH: usize = 3;

static NO_COLLAPSED_GROUPS: std::sync::LazyLock<HashSet<String>> =
    std::sync::LazyLock::new(HashSet::new);

#[cfg(test)]
thread_local! {
    static UNCACHED_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts sections a render had to compute because the cache missed.
pub(super) fn record_uncached_build() {
    #[cfg(test)]
    UNCACHED_BUILDS.with(|builds| builds.set(builds.get() + 1));
}

#[cfg(test)]
pub(super) fn uncached_builds() -> u64 {
    UNCACHED_BUILDS.with(std::cell::Cell::get)
}

/// One drawn line of a workspace entry.
#[derive(Clone)]
pub(super) struct SpaceRow {
    pub(super) tokens: Vec<ResolvedToken>,
    /// Extra columns after the row's prefix. Non-zero only on label
    /// continuation rows, so they line up under the label column.
    pub(super) indent: u16,
}

#[derive(PartialEq, Eq, Clone)]
pub(super) struct SpaceLayoutKey {
    pub(super) boot_id: String,
    pub(super) revision: u64,
    pub(super) generation: Option<u64>,
    /// Width of the rect a workspace row is drawn into.
    pub(super) content_width: u16,
    pub(super) mode: SpaceListMode,
    pub(super) filter: Option<String>,
    pub(super) collapsed_digest: u64,
    pub(super) indicators: crate::config::StatusIndicatorStyle,
    /// Bumped whenever the client stores a snapshot or edits one in place:
    /// acknowledging a finished agent rewrites statuses without a new revision.
    pub(super) snapshot_epoch: u64,
    pub(super) spaces: SpacesSidebarConfig,
}

#[derive(Clone)]
pub(super) struct SpaceSection {
    pub(super) key: SpaceLayoutKey,
    pub(super) entries: Vec<WorkspaceEntry>,
    /// Drawn rows of each entry, labels already wrapped.
    pub(super) rows: Vec<Vec<SpaceRow>>,
    pub(super) statuses: Vec<AgentStatus>,
}

impl SpaceSection {
    pub(super) fn row_height(&self, position: usize) -> u16 {
        self.rows.get(position).map_or(1, |rows| {
            u16::try_from(rows.len().max(1)).unwrap_or(u16::MAX)
        })
    }

    /// Height of each entry and the gap drawn after it within this section.
    pub(super) fn heights_and_gaps(&self, row_gap: u16) -> (Vec<u16>, Vec<u16>) {
        let heights = (0..self.entries.len())
            .map(|position| self.row_height(position))
            .collect();
        let gaps = (0..self.entries.len())
            .map(|position| {
                self.entries
                    .get(position + 1)
                    .map_or(0, |next| u16::from(!next.indented) * row_gap)
            })
            .collect();
        (heights, gaps)
    }
}

/// Space rows of one machine in the mobile switcher.
#[derive(Clone)]
pub(super) struct MobileSection {
    pub(super) key: SpaceLayoutKey,
    pub(super) endpoint_label: String,
    pub(super) entries: Vec<WorkspaceEntry>,
    /// Wrapped `machine · label` lines of each entry.
    pub(super) labels: Vec<Vec<String>>,
}

#[derive(Default)]
pub(super) struct SpaceLayoutCache {
    sections: HashMap<ClientEndpointId, SpaceSection>,
    mobile: HashMap<ClientEndpointId, MobileSection>,
    #[cfg(test)]
    pub(super) computations: u64,
}

impl SpaceLayoutCache {
    #[cfg(test)]
    pub(super) fn section(&self, endpoint: &ClientEndpointId) -> Option<&SpaceSection> {
        self.sections.get(endpoint)
    }

    /// The cached mobile section of `endpoint` when it was built for `key`.
    pub(super) fn mobile_section(
        &self,
        endpoint: &ClientEndpointId,
        key: &SpaceLayoutKey,
        endpoint_label: &str,
    ) -> Option<&MobileSection> {
        self.mobile
            .get(endpoint)
            .filter(|section| section.key == *key && section.endpoint_label == endpoint_label)
    }

    fn record_computations(&mut self, _count: u64) {
        #[cfg(test)]
        {
            self.computations += _count;
        }
    }
}

/// Inputs shared by every machine's section.
pub(super) struct SpaceLayoutInputs<'a> {
    pub(super) config: &'a ClientShellConfig,
    pub(super) mode: SpaceListMode,
    pub(super) filter: Option<&'a str>,
    pub(super) snapshot_epoch: u64,
}

/// One machine in the space list.
pub(super) struct SpaceSource<'a> {
    pub(super) endpoint_id: &'a ClientEndpointId,
    /// `None` when the machine is collapsed or has no snapshot yet: only its
    /// header row is drawn.
    pub(super) snapshot: Option<&'a ClientShellSnapshot>,
    pub(super) generation: Option<u64>,
    pub(super) collapsed_groups: &'a HashSet<String>,
}

impl SpaceLayoutInputs<'_> {
    pub(super) fn key(
        &self,
        source: &SpaceSource<'_>,
        snapshot: &ClientShellSnapshot,
        content_width: u16,
    ) -> SpaceLayoutKey {
        SpaceLayoutKey {
            boot_id: snapshot.boot_id.clone(),
            revision: snapshot.revision,
            generation: source.generation,
            content_width,
            mode: self.mode,
            filter: self.filter.map(str::to_owned),
            collapsed_digest: collapsed_digest(source.collapsed_groups),
            indicators: self.config.status_indicators,
            snapshot_epoch: self.snapshot_epoch,
            spaces: self.config.spaces.clone(),
        }
    }
}

fn collapsed_digest(groups: &HashSet<String>) -> u64 {
    // Order-independent: HashSet iteration order is arbitrary.
    groups.iter().fold(groups.len() as u64, |digest, key| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        digest.wrapping_add(hasher.finish())
    })
}

/// Machines of the multi-machine sidebar in display order.
pub(super) fn machine_sources<'a>(
    endpoints: &'a [ClientShellEndpoint],
    collapsed_endpoints: &HashSet<ClientEndpointId>,
    local_groups: &'a HashSet<String>,
    remote_groups: &'a HashMap<ClientEndpointId, HashSet<String>>,
) -> Vec<SpaceSource<'a>> {
    endpoints
        .iter()
        .map(|endpoint| SpaceSource {
            endpoint_id: &endpoint.endpoint_id,
            snapshot: endpoint
                .snapshot
                .as_deref()
                .filter(|_| !collapsed_endpoints.contains(&endpoint.endpoint_id)),
            generation: endpoint.snapshot_generation,
            collapsed_groups: if endpoint.endpoint_id.is_local() {
                local_groups
            } else {
                remote_groups
                    .get(&endpoint.endpoint_id)
                    .unwrap_or(&NO_COLLAPSED_GROUPS)
            },
        })
        .collect()
}

/// Prefix width of an entry's first row, which label continuation rows reuse.
pub(super) fn first_row_prefix_width(entry: &WorkspaceEntry) -> usize {
    if entry.indented {
        display_width(&tree_prefix(entry, 0))
    } else {
        1
    }
}

/// Prefix drawn on a label continuation row: the tree guides of the entry,
/// as wide as its first-row prefix.
pub(super) fn continuation_prefix(entry: &WorkspaceEntry) -> String {
    if entry.indented {
        tree_prefix(entry, 1)
            .chars()
            .take(first_row_prefix_width(entry))
            .collect()
    } else {
        " ".to_owned()
    }
}

fn build_section(
    key: SpaceLayoutKey,
    snapshot: &ClientShellSnapshot,
    inputs: &SpaceLayoutInputs<'_>,
    collapsed_groups: &HashSet<String>,
) -> SpaceSection {
    let view = SpaceListView::new(inputs.mode, collapsed_groups).with_filter(inputs.filter);
    let entries = space_entries(snapshot, &view);
    let statuses = displayed_space_statuses(snapshot, &entries, &view);
    let row_width = usize::from(key.content_width).saturating_sub(ROW_RIGHT_MARGIN);
    let (entries, rows) = entries
        .iter()
        .zip(&statuses)
        .map(|(entry, status)| {
            let Some(workspace) = snapshot.workspaces.get(entry.index) else {
                return (*entry, Vec::new());
            };
            let tokens = workspace_rows(workspace, *status, entry, &inputs.config.spaces);
            let icon_width = display_width(status_icon(*status, inputs.config.status_indicators));
            let entry = if entry.indented {
                with_drawn_depth(
                    entry,
                    max_drawn_depth(row_width, label_offset(&tokens, icon_width)),
                )
            } else {
                *entry
            };
            let rows = wrap_space_rows(
                tokens,
                row_width,
                first_row_prefix_width(&entry),
                icon_width,
            );
            (entry, rows)
        })
        .unzip();
    SpaceSection {
        key,
        entries,
        rows,
        statuses,
    }
}

/// Deepest tree level whose guides still leave a label [`MIN_LABEL_WIDTH`]
/// columns in a row `row_width` wide, when the label starts `label_offset`
/// columns after the first-row prefix.
pub(super) fn max_drawn_depth(row_width: usize, label_offset: usize) -> u8 {
    // A nested first-row prefix is one level wider than its depth.
    let levels = row_width.saturating_sub(label_offset + MIN_LABEL_WIDTH) / TREE_LEVEL_WIDTH;
    u8::try_from(levels.saturating_sub(1)).unwrap_or(u8::MAX)
}

/// Widest column, counted from the first-row prefix, at which a label line
/// of these rows starts.
fn label_offset(rows: &[Vec<ResolvedToken>], icon_width: usize) -> usize {
    rows.iter()
        .enumerate()
        .filter_map(|(row_index, tokens)| {
            let label_at = tokens
                .iter()
                .position(|token| matches!(token.kind, ResolvedTokenKind::Workspace(_)))?;
            let extra = if row_index == 0 {
                0
            } else {
                LATER_ROW_EXTRA_PREFIX
            };
            Some(extra + label_column(tokens, label_at, icon_width))
        })
        .max()
        .unwrap_or(0)
}

/// Columns before the token at `label_at`, separators included.
fn label_column(tokens: &[ResolvedToken], label_at: usize, icon_width: usize) -> usize {
    (0..=label_at)
        .map(|index| {
            let separator = index.checked_sub(1).map_or(0, |previous| {
                display_width(crate::ui::sidebar_token_separator(
                    &tokens[previous],
                    &tokens[index],
                ))
            });
            let width = if index < label_at {
                token_width(&tokens[index].kind, icon_width)
            } else {
                0
            };
            separator + width
        })
        .sum()
}

/// Body geometry of the space list a set of sections is fitted to.
pub(super) struct SpaceBody {
    pub(super) area: Rect,
    /// Workspace rows sit under machine header rows, indented two columns.
    pub(super) machines: bool,
    pub(super) row_gap: u16,
}

impl SpaceBody {
    fn widths(&self) -> (u16, Option<u16>) {
        let nested = if self.machines { 2 } else { 0 };
        let full = self.area.width.saturating_sub(nested);
        let narrow =
            (self.area.width > 1).then(|| self.area.width.saturating_sub(1).saturating_sub(nested));
        (full, narrow)
    }

    fn overflows(
        &self,
        sections: &HashMap<ClientEndpointId, SpaceSection>,
        sources: &[SpaceSource<'_>],
    ) -> bool {
        let mut heights = Vec::new();
        let mut gaps = Vec::new();
        for source in sources {
            if self.machines {
                heights.push(1);
                gaps.push(0);
            }
            if let Some(section) = source
                .snapshot
                .and_then(|_| sections.get(source.endpoint_id))
            {
                let (section_heights, section_gaps) = section.heights_and_gaps(self.row_gap);
                heights.extend(section_heights);
                gaps.extend(section_gaps);
            }
        }
        self.area.width > 1
            && super::scroll::list_scroll_metrics(&heights, &gaps, self.area.height, 0)
                .max_offset_from_bottom
                > 0
    }
}

fn cached_at(
    sections: &HashMap<ClientEndpointId, SpaceSection>,
    inputs: &SpaceLayoutInputs<'_>,
    sources: &[SpaceSource<'_>],
    width: u16,
) -> bool {
    sources.iter().all(|source| {
        source.snapshot.is_none_or(|snapshot| {
            sections
                .get(source.endpoint_id)
                .is_some_and(|section| section.key == inputs.key(source, snapshot, width))
        })
    })
}

/// True when `sections` already hold what [`fit_sections`] would build: every
/// machine at the full width without a scrollbar, or one column narrower with
/// one.
fn layout_is_current(
    sections: &HashMap<ClientEndpointId, SpaceSection>,
    inputs: &SpaceLayoutInputs<'_>,
    sources: &[SpaceSource<'_>],
    body: &SpaceBody,
) -> bool {
    let (full, narrow) = body.widths();
    let current_at = |width| cached_at(sections, inputs, sources, width);
    let overflows = || body.overflows(sections, sources);
    (narrow.is_some_and(current_at) && overflows()) || (current_at(full) && !overflows())
}

/// Builds the sections whose key changed and returns how many were built.
/// When the rows need a scrollbar they are rebuilt once, a column narrower.
fn fit_sections(
    sections: &mut HashMap<ClientEndpointId, SpaceSection>,
    inputs: &SpaceLayoutInputs<'_>,
    sources: &[SpaceSource<'_>],
    body: &SpaceBody,
) -> u64 {
    if layout_is_current(sections, inputs, sources, body) {
        return 0;
    }
    let (full, narrow) = body.widths();
    let mut built = 0;
    let mut build_at = |sections: &mut HashMap<ClientEndpointId, SpaceSection>, width| {
        for source in sources {
            let Some(snapshot) = source.snapshot else {
                continue;
            };
            let key = inputs.key(source, snapshot, width);
            if sections
                .get(source.endpoint_id)
                .is_some_and(|section| section.key == key)
            {
                continue;
            }
            let section = build_section(key, snapshot, inputs, source.collapsed_groups);
            sections.insert(source.endpoint_id.clone(), section);
            built += 1;
        }
    };
    build_at(sections, full);
    if let Some(narrow) = narrow.filter(|_| body.overflows(sections, sources)) {
        build_at(sections, narrow);
    }
    built
}

/// Sections for `sources`: the cached ones when they match these inputs,
/// otherwise computed here. Composition refreshes the cache before every
/// frame, so only renders that skip it (tests) compute.
pub(super) fn resolve_sections<'a>(
    cache: &'a SpaceLayoutCache,
    inputs: &SpaceLayoutInputs<'_>,
    sources: &[SpaceSource<'_>],
    body: &SpaceBody,
) -> Cow<'a, HashMap<ClientEndpointId, SpaceSection>> {
    if layout_is_current(&cache.sections, inputs, sources, body) {
        return Cow::Borrowed(&cache.sections);
    }
    let mut sections = HashMap::new();
    fit_sections(&mut sections, inputs, sources, body);
    record_uncached_build();
    Cow::Owned(sections)
}

/// Key of a machine's mobile switcher section: no filter and no collapsed
/// groups, sized to the switcher's content width.
pub(super) fn mobile_space_key(
    config: &ClientShellConfig,
    mode: SpaceListMode,
    snapshot_epoch: u64,
    endpoint: &ClientShellEndpoint,
    snapshot: &ClientShellSnapshot,
    content_width: u16,
) -> SpaceLayoutKey {
    let inputs = SpaceLayoutInputs {
        config,
        mode,
        filter: None,
        snapshot_epoch,
    };
    let source = SpaceSource {
        endpoint_id: &endpoint.endpoint_id,
        snapshot: Some(snapshot),
        generation: endpoint.snapshot_generation,
        collapsed_groups: &NO_COLLAPSED_GROUPS,
    };
    inputs.key(&source, snapshot, content_width)
}

impl ClientShellState {
    /// Fresh sidebar sections for the next frame; rebuilds only machines whose
    /// key changed.
    pub(super) fn refresh_space_layout(&mut self, sidebar: Rect) {
        if self.sidebar_collapsed {
            return;
        }
        self.refresh_space_sections(sidebar, self.endpoints.len() > 1);
    }

    /// `machines` selects the multi-machine sidebar layout.
    pub(super) fn refresh_space_sections(&mut self, sidebar: Rect, machines: bool) {
        if sidebar.is_empty() {
            return;
        }
        let (workspace_area, _) =
            crate::ui::expanded_sidebar_sections(sidebar, self.sidebar_section_split);
        let body = SpaceBody {
            area: Rect::new(
                workspace_area.x,
                workspace_area.y.saturating_add(WORKSPACE_HEADER_ROWS),
                workspace_area.width,
                workspace_area
                    .height
                    .saturating_sub(WORKSPACE_HEADER_ROWS + 1),
            ),
            machines,
            row_gap: self.config.spaces.row_gap,
        };
        let filter = self.sidebar_space_filter();
        let inputs = SpaceLayoutInputs {
            config: &self.config,
            mode: self.space_list_mode,
            filter: filter.as_deref(),
            snapshot_epoch: self.snapshot_epoch,
        };
        let sources = if machines {
            machine_sources(
                &self.endpoints,
                &self.collapsed_endpoints,
                &self.collapsed_groups,
                &self.remote_collapsed_groups,
            )
        } else {
            vec![SpaceSource {
                endpoint_id: &self.active_endpoint_id,
                snapshot: self.snapshot.as_deref(),
                generation: self.active_snapshot_generation,
                collapsed_groups: &self.collapsed_groups,
            }]
        };
        let cache = &mut self.space_layout;
        let built = fit_sections(&mut cache.sections, &inputs, &sources, &body);
        cache.sections.retain(|endpoint_id, _| {
            sources
                .iter()
                .any(|source| source.endpoint_id == endpoint_id && source.snapshot.is_some())
        });
        cache.record_computations(built);
    }

    /// Fresh mobile switcher sections for the next frame.
    pub(super) fn refresh_mobile_space_layout(&mut self, content_width: u16) {
        let cache = &mut self.space_layout;
        let mut built = 0;
        for endpoint in &self.endpoints {
            let Some(snapshot) = endpoint.snapshot.as_deref() else {
                continue;
            };
            let key = mobile_space_key(
                &self.config,
                self.space_list_mode,
                self.snapshot_epoch,
                endpoint,
                snapshot,
                content_width,
            );
            if cache
                .mobile_section(&endpoint.endpoint_id, &key, &endpoint.label)
                .is_some()
            {
                continue;
            }
            let section = super::mobile::mobile_space_section(key, &endpoint.label, snapshot);
            cache.mobile.insert(endpoint.endpoint_id.clone(), section);
            built += 1;
        }
        cache.mobile.retain(|endpoint_id, _| {
            self.endpoints
                .iter()
                .any(|endpoint| &endpoint.endpoint_id == endpoint_id && endpoint.snapshot.is_some())
        });
        cache.record_computations(built);
    }

    /// Search text applied to the expanded sidebar.
    pub(super) fn sidebar_space_filter(&self) -> Option<String> {
        self.space_search
            .as_ref()
            .filter(|_| self.mode == ClientShellMode::Navigate && !self.mobile_layout_active())
            .and_then(|search| search.filter())
    }
}
/// Splits `label` into lines: the first at most `first_width` columns wide,
/// the rest at most `rest_width`. Breaks at the last whitespace that fits,
/// dropping it, otherwise mid-word by character width. Every line holds at
/// least one character, so nothing is lost when a width is too small.
pub(super) fn wrap_label(label: &str, first_width: usize, rest_width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = label;
    let mut width = first_width.max(1);
    while display_width(rest) > width {
        let mut used = 0;
        let mut fit_end = 0;
        let mut break_at = None;
        for (index, ch) in rest.char_indices() {
            if index > 0 && ch.is_whitespace() {
                break_at = Some((index, ch.len_utf8()));
            }
            used += unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if used > width {
                break;
            }
            fit_end = index + ch.len_utf8();
        }
        let (line_end, next_start) = match break_at {
            Some((index, len)) => (index, index + len),
            None if fit_end > 0 => (fit_end, fit_end),
            None => {
                let len = rest.chars().next().map_or(rest.len(), char::len_utf8);
                (len, len)
            }
        };
        lines.push(rest[..line_end].to_owned());
        rest = &rest[next_start..];
        width = rest_width.max(1);
    }
    if !rest.is_empty() || lines.is_empty() {
        lines.push(rest.to_owned());
    }
    lines
}

fn token_width(kind: &ResolvedTokenKind, icon_width: usize) -> usize {
    match kind {
        ResolvedTokenKind::StateIcon => icon_width,
        ResolvedTokenKind::GitStatus { ahead, behind } => {
            usize::from(*ahead > 0) * display_width(&format!("↑{ahead}"))
                + usize::from(*behind > 0) * display_width(&format!("↓{behind}"))
                + usize::from(*ahead > 0 && *behind > 0)
        }
        ResolvedTokenKind::StateText(text)
        | ResolvedTokenKind::Machine(text)
        | ResolvedTokenKind::Workspace(text)
        | ResolvedTokenKind::Tab(text)
        | ResolvedTokenKind::Pane(text)
        | ResolvedTokenKind::Agent(text)
        | ResolvedTokenKind::TerminalTitle(text)
        | ResolvedTokenKind::Branch(text)
        | ResolvedTokenKind::Custom(text) => display_width(text),
    }
}

fn flexible(kind: &ResolvedTokenKind) -> bool {
    !matches!(
        kind,
        ResolvedTokenKind::StateIcon | ResolvedTokenKind::GitStatus { .. }
    )
}

/// Wraps the workspace label of configured sidebar rows. `row_width` is the
/// columns a row may fill, prefix included; `continuation_prefix_width` is the
/// first row's prefix, which continuation rows reuse. The label's row keeps
/// its other tokens; the label lines after the first become rows right after
/// it, indented to the label column.
pub(super) fn wrap_space_rows(
    rows: Vec<Vec<ResolvedToken>>,
    row_width: usize,
    continuation_prefix_width: usize,
    icon_width: usize,
) -> Vec<SpaceRow> {
    let mut wrapped = Vec::with_capacity(rows.len());
    for (row_index, mut tokens) in rows.into_iter().enumerate() {
        let Some((label_at, label)) =
            tokens
                .iter()
                .enumerate()
                .find_map(|(index, token)| match &token.kind {
                    ResolvedTokenKind::Workspace(label) => Some((index, label.clone())),
                    _ => None,
                })
        else {
            wrapped.push(SpaceRow { tokens, indent: 0 });
            continue;
        };
        let widths = tokens
            .iter()
            .map(|token| token_width(&token.kind, icon_width))
            .collect::<Vec<_>>();
        let separators = (0..tokens.len())
            .map(|index| {
                index.checked_sub(1).map_or(0, |previous| {
                    display_width(crate::ui::sidebar_token_separator(
                        &tokens[previous],
                        &tokens[index],
                    ))
                })
            })
            .collect::<Vec<_>>();
        let row_prefix = continuation_prefix_width
            + if row_index == 0 {
                0
            } else {
                LATER_ROW_EXTRA_PREFIX
            };
        let available = row_width.saturating_sub(row_prefix);
        let label_column = label_column(&tokens, label_at, icon_width);
        let others =
            widths.iter().sum::<usize>() + separators.iter().sum::<usize>() - widths[label_at];
        // When the other tokens do not fit beside the label, the token renderer
        // shares the room evenly; a line no wider than that share is never cut.
        let fixed = separators.iter().sum::<usize>()
            + tokens
                .iter()
                .zip(&widths)
                .filter(|(token, _)| !flexible(&token.kind))
                .map(|(_, width)| width)
                .sum::<usize>();
        let flexible_count = tokens
            .iter()
            .zip(&widths)
            .filter(|(token, width)| flexible(&token.kind) && **width > 0)
            .count()
            .max(1);
        let share = available.saturating_sub(fixed) / flexible_count;
        let first_width = available.saturating_sub(others).max(share);
        let indent = row_prefix - continuation_prefix_width + label_column;
        // A zero indent marks a regular row, which draws the wider later-row prefix.
        let rest_width = row_width.saturating_sub(
            continuation_prefix_width
                + if indent > 0 {
                    indent
                } else {
                    LATER_ROW_EXTRA_PREFIX
                },
        );
        if available < label_column + MIN_LABEL_WIDTH {
            // Callers fold tree guides so every list row keeps this much room
            // for its label. A narrower rect is a compact rail, not a list:
            // wrapping there would stack one-column slivers and push the
            // other spaces out of reach, so the row is drawn as configured.
            wrapped.push(SpaceRow { tokens, indent: 0 });
            continue;
        }
        let mut lines = wrap_label(&label, first_width, rest_width).into_iter();
        let style = tokens[label_at].style;
        if let Some(first) = lines.next() {
            tokens[label_at].kind = ResolvedTokenKind::Workspace(first);
        }
        wrapped.push(SpaceRow { tokens, indent: 0 });
        let indent = u16::try_from(indent).unwrap_or(u16::MAX);
        wrapped.extend(lines.map(|line| SpaceRow {
            tokens: vec![ResolvedToken {
                kind: ResolvedTokenKind::Workspace(line),
                style,
            }],
            indent,
        }));
    }
    wrapped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SidebarTokenStyle;
    use crate::ui::{ResolvedToken, ResolvedTokenKind};

    fn token(kind: ResolvedTokenKind) -> ResolvedToken {
        ResolvedToken {
            kind,
            style: SidebarTokenStyle::default(),
        }
    }

    fn label_of(row: &SpaceRow) -> Option<&str> {
        row.tokens.iter().find_map(|token| match &token.kind {
            ResolvedTokenKind::Workspace(label) => Some(label.as_str()),
            _ => None,
        })
    }

    #[test]
    fn wrap_label_breaks_at_whitespace_then_hard_breaks() {
        assert_eq!(
            wrap_label("wave reviewer MED-6620", 10, 10),
            vec!["wave", "reviewer", "MED-6620"]
        );
        assert_eq!(
            wrap_label("abcdefghijkl", 5, 5),
            vec!["abcde", "fghij", "kl"]
        );
        assert_eq!(wrap_label("short", 10, 10), vec!["short"]);
        assert_eq!(wrap_label("one two three", 7, 5), vec!["one two", "three"]);
    }

    #[test]
    fn wrap_label_respects_wide_chars() {
        let chunks = wrap_label("日本語ラベル", 5, 5);
        assert_eq!(chunks.concat(), "日本語ラベル");
        assert!(chunks.len() >= 3, "{chunks:?}");
        for chunk in &chunks {
            assert!(crate::ui::display_width(chunk) <= 5, "{chunk}");
        }
        assert_eq!(wrap_label("日本", 1, 1), vec!["日", "本"]);
    }

    #[test]
    fn wrap_keeps_status_tokens_on_first_line() {
        let rows = vec![
            vec![
                token(ResolvedTokenKind::StateIcon),
                token(ResolvedTokenKind::Workspace(
                    "wave reviewer MED-6620".into(),
                )),
            ],
            vec![token(ResolvedTokenKind::Branch("main".into()))],
        ];
        let wrapped = wrap_space_rows(rows, 13, 1, 1);
        assert_eq!(wrapped.len(), 4);
        assert_eq!(wrapped[0].tokens[0].kind, ResolvedTokenKind::StateIcon);
        assert_eq!(label_of(&wrapped[0]), Some("wave"));
        assert_eq!(wrapped[0].indent, 0);
        assert_eq!(label_of(&wrapped[1]), Some("reviewer"));
        assert_eq!(label_of(&wrapped[2]), Some("MED-6620"));
        assert_eq!(wrapped[1].tokens.len(), 1);
        assert_eq!(
            wrapped[3].tokens[0].kind,
            ResolvedTokenKind::Branch("main".into())
        );
        assert_eq!(wrapped[3].indent, 0);
    }

    #[test]
    fn wrap_continuation_rows_indent_to_label_column() {
        let icon_width = 1;
        let rows = vec![vec![
            token(ResolvedTokenKind::StateIcon),
            token(ResolvedTokenKind::Workspace(
                "a label long enough to wrap twice".into(),
            )),
        ]];
        let wrapped = wrap_space_rows(rows, 16, 6, icon_width);
        assert!(wrapped.len() > 2);
        for row in &wrapped[1..] {
            assert_eq!(row.indent, icon_width as u16 + 1);
        }
        let fits = vec![vec![
            token(ResolvedTokenKind::StateIcon),
            token(ResolvedTokenKind::Workspace("short".into())),
        ]];
        assert_eq!(wrap_space_rows(fits, 16, 6, icon_width).len(), 1);
    }

    #[test]
    fn wrap_in_narrow_sidebar_never_drops_characters() {
        let label = "abcdefghijklmnopqrstuvwxyz0123456789ABCD";
        let rows = vec![vec![
            token(ResolvedTokenKind::StateIcon),
            token(ResolvedTokenKind::Workspace(label.into())),
        ]];
        let wrapped = wrap_space_rows(rows.clone(), 12, 1, 1);
        assert!(wrapped.len() > 2, "row width 12 must wrap");
        let joined = wrapped.iter().filter_map(label_of).collect::<String>();
        assert_eq!(joined, label);
        // First line: 12 columns minus prefix 1, icon 1 and separator 1.
        assert_eq!(label_of(&wrapped[0]).map(display_width), Some(9));
        for row in &wrapped[1..] {
            assert_eq!(row.indent, 2);
            assert!(label_of(row).is_some_and(|line| display_width(line) <= 9));
        }
        // A rect too narrow for any list row keeps one row per space.
        assert_eq!(wrap_space_rows(rows, 3, 1, 1).len(), 1);
        assert!(wrap_label(label, 0, 0)
            .iter()
            .all(|chunk| !chunk.is_empty()));
    }

    #[test]
    fn layout_cache_reuses_until_revision_width_mode_or_filter_changes() {
        let mut state = ClientShellState::new(ClientShellConfig::from_config(
            &crate::config::Config::default(),
        ));
        state.set_snapshot(Box::new(super::super::tests::snapshot()));
        let sidebar = Rect::new(0, 0, 26, 30);
        state.refresh_space_layout(sidebar);
        state.refresh_space_layout(sidebar);
        assert_eq!(state.space_layout.computations, 1);
        assert!(state
            .space_layout
            .section(&ClientEndpointId::Local)
            .is_some());

        let mut next = state.snapshot.as_deref().expect("snapshot").clone();
        next.revision = 2;
        state.set_snapshot(Box::new(next));
        state.refresh_space_layout(sidebar);
        state.refresh_space_layout(sidebar);
        assert_eq!(state.space_layout.computations, 2);

        let wider = Rect::new(0, 0, 30, 30);
        state.refresh_space_layout(wider);
        state.refresh_space_layout(wider);
        assert_eq!(state.space_layout.computations, 3);

        state.space_list_mode = SpaceListMode::Tree;
        state.refresh_space_layout(wider);
        state.refresh_space_layout(wider);
        assert_eq!(state.space_layout.computations, 4);

        state.mode = ClientShellMode::Navigate;
        state.space_search = Some(super::super::space_search::SpaceSearch {
            query: TextEditor::from("client"),
        });
        state.refresh_space_layout(wider);
        state.refresh_space_layout(wider);
        assert_eq!(state.space_layout.computations, 5);

        state.collapsed_groups.insert("tree:ws_1".into());
        state.refresh_space_layout(wider);
        assert_eq!(state.space_layout.computations, 6);
    }
}
