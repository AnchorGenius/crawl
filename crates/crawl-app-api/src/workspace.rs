use serde::{Deserialize, Serialize};

use crate::PageInspectorData;

/// Maximum number of open workspace tabs before the oldest inactive non-pinned tab is recycled.
pub const MAX_WORKSPACE_TABS: usize = 10;

/// Maximum per-pane Back/Forward jump history entries (`Alt+Left` / `Alt+Right`).
pub const MAX_JUMP_HISTORY: usize = 32;

/// Active sub-section inside a Page Detail view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageSection {
    #[default]
    Overview,
    Content,
    Schema,
    Inlinks,
    Outlinks,
    History,
}

/// Top-level drill-down hub destinations anchored beneath `Overview`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrawlHub {
    Architecture,
    Templates,
    Issues,
    Outliers,
    Signals,
}

impl CrawlHub {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Architecture => "Architecture & Depth",
            Self::Templates => "Templates",
            Self::Issues => "Issues & Causes",
            Self::Outliers => "Outliers & Triage",
            Self::Signals => "Performance & Links",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Architecture => "Architecture",
            Self::Templates => "Templates",
            Self::Issues => "Issues",
            Self::Outliers => "Outliers",
            Self::Signals => "Signals",
        }
    }

    pub const fn all() -> [Self; 5] {
        [
            Self::Architecture,
            Self::Templates,
            Self::Issues,
            Self::Outliers,
            Self::Signals,
        ]
    }
}

/// Structural navigation destination inside AnchorGenius Crawl.
///
/// Follows a fixed site hierarchy (`Overview -> Hub`, `Overview -> Template -> Page`,
/// `Overview -> [Template ->] Ledger`) while also supporting IDE-style `Alt+Left` / `Alt+Right`
/// per-pane jump history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspaceRoute {
    Overview,
    Hub {
        hub: CrawlHub,
        #[serde(default)]
        focus: Option<String>,
    },
    Template {
        template_id: String,
    },
    Page {
        page_id: i64,
        #[serde(default)]
        run_id: Option<i64>,
        template_id: String,
        url: String,
        status_code: u16,
        section: PageSection,
        /// Optional lightweight origin URL when walking an internal link from another page.
        via_url: Option<String>,
    },
    Ledger {
        template_scope: Option<String>,
        issue_scope: Option<String>,
    },
}

/// One step in a route's structural breadcrumb trail (from Level 0 `Overview` down to the current node).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructuralCrumb {
    pub label: String,
    pub target: WorkspaceRoute,
    pub is_current: bool,
}

impl WorkspaceRoute {
    /// Stable deduplication key for tab reuse (independent of sub-section, focus, or `via_url`).
    pub fn identity_key(&self) -> String {
        match self {
            Self::Overview => "overview".to_owned(),
            Self::Hub { hub, .. } => format!("hub:{hub:?}").to_ascii_lowercase(),
            Self::Template { template_id } => format!("tpl:{template_id}"),
            Self::Page { page_id, .. } => format!("page:{page_id}"),
            Self::Ledger {
                template_scope,
                issue_scope,
            } => format!(
                "ledger:{}:{}",
                template_scope.as_deref().unwrap_or("*"),
                issue_scope.as_deref().unwrap_or("*")
            ),
        }
    }

    /// Structural hierarchy depth (`0 = Overview`, `1 = Hub / Template / Sitewide Ledger`, `2 = Page / Scoped Ledger`).
    pub const fn level(&self) -> u8 {
        match self {
            Self::Overview => 0,
            Self::Hub { .. } => 1,
            Self::Template { .. } => 1,
            Self::Ledger { template_scope, .. } => {
                if template_scope.is_some() {
                    2
                } else {
                    1
                }
            }
            Self::Page { .. } => 2,
        }
    }

    /// True if this route is a container list/overview (used for Master-Detail split routing).
    pub const fn is_container(&self) -> bool {
        matches!(
            self,
            Self::Overview | Self::Hub { .. } | Self::Template { .. } | Self::Ledger { .. }
        )
    }

    /// Structural parent one level up (`None` only for `Overview`).
    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::Overview => None,
            Self::Hub { .. } => Some(Self::Overview),
            Self::Template { .. } => Some(Self::Overview),
            Self::Page { template_id, .. } => Some(Self::Template {
                template_id: template_id.clone(),
            }),
            Self::Ledger { template_scope, .. } => match template_scope {
                Some(tpl) => Some(Self::Template {
                    template_id: tpl.clone(),
                }),
                None => Some(Self::Overview),
            },
        }
    }

    /// Full ordered structural path from `Overview` down to `self`.
    pub fn structural_path(&self) -> Vec<StructuralCrumb> {
        match self {
            Self::Overview => vec![StructuralCrumb {
                label: "Site Summary".to_owned(),
                target: Self::Overview,
                is_current: true,
            }],
            Self::Hub { hub, .. } => vec![
                StructuralCrumb {
                    label: "Site Summary".to_owned(),
                    target: Self::Overview,
                    is_current: false,
                },
                StructuralCrumb {
                    label: hub.label().to_owned(),
                    target: self.clone(),
                    is_current: true,
                },
            ],
            Self::Template { template_id } => vec![
                StructuralCrumb {
                    label: "Site Summary".to_owned(),
                    target: Self::Overview,
                    is_current: false,
                },
                StructuralCrumb {
                    label: format!("Template: {template_id}"),
                    target: self.clone(),
                    is_current: true,
                },
            ],
            Self::Page {
                template_id, url, ..
            } => vec![
                StructuralCrumb {
                    label: "Site Summary".to_owned(),
                    target: Self::Overview,
                    is_current: false,
                },
                StructuralCrumb {
                    label: format!("Template: {template_id}"),
                    target: Self::Template {
                        template_id: template_id.clone(),
                    },
                    is_current: false,
                },
                StructuralCrumb {
                    label: short_url_path(url),
                    target: self.clone(),
                    is_current: true,
                },
            ],
            Self::Ledger {
                template_scope,
                issue_scope,
            } => {
                let mut crumbs = vec![StructuralCrumb {
                    label: "Site Summary".to_owned(),
                    target: Self::Overview,
                    is_current: false,
                }];
                if let Some(tpl) = template_scope {
                    crumbs.push(StructuralCrumb {
                        label: format!("Template: {tpl}"),
                        target: Self::Template {
                            template_id: tpl.clone(),
                        },
                        is_current: false,
                    });
                }
                let lbl = match issue_scope {
                    Some(code) => format!("Ledger: {code}"),
                    None => "URL Ledger".to_owned(),
                };
                crumbs.push(StructuralCrumb {
                    label: lbl,
                    target: self.clone(),
                    is_current: true,
                });
                crumbs
            }
        }
    }

    /// Compact label for workspace tabs.
    pub fn tab_title(&self) -> String {
        match self {
            Self::Overview => "Site Summary".to_owned(),
            Self::Hub { hub, .. } => hub.label().to_owned(),
            Self::Template { template_id } => template_id.clone(),
            Self::Page {
                run_id,
                url,
                status_code,
                ..
            } => {
                let path = short_url_path(url);
                let run_prefix = run_id.map(|r| format!("#{r} · ")).unwrap_or_default();
                if *status_code > 0 {
                    format!("{run_prefix}{status_code} {path}")
                } else {
                    format!("{run_prefix}{path}")
                }
            }
            Self::Ledger {
                template_scope,
                issue_scope,
            } => match (template_scope, issue_scope) {
                (Some(tpl), Some(code)) => format!("Ledger · {tpl} ({code})"),
                (Some(tpl), None) => format!("Ledger · {tpl}"),
                (None, Some(code)) => format!("Ledger · {code}"),
                (None, None) => "URL Ledger".to_owned(),
            },
        }
    }

    pub const fn page_id(&self) -> Option<i64> {
        match self {
            Self::Page { page_id, .. } => Some(*page_id),
            _ => None,
        }
    }

    pub const fn hub(&self) -> Option<CrawlHub> {
        match self {
            Self::Hub { hub, .. } => Some(*hub),
            _ => None,
        }
    }

    pub fn template_id(&self) -> Option<&str> {
        match self {
            Self::Template { template_id } | Self::Page { template_id, .. } => {
                Some(template_id.as_str())
            }
            Self::Ledger { template_scope, .. } => template_scope.as_deref(),
            Self::Overview | Self::Hub { .. } => None,
        }
    }
}

/// Which split pane slot owns an interaction or displays a tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneSlot {
    #[default]
    Primary,
    Secondary,
}

impl PaneSlot {
    pub const fn other(self) -> Self {
        match self {
            Self::Primary => Self::Secondary,
            Self::Secondary => Self::Primary,
        }
    }
}

/// Swappable navigation policy so tab and split behavior can be changed in one place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpenBehavior {
    /// Open items in a deduplicated new tab; in Master-Detail split, target the secondary pane.
    #[default]
    SmartTabsAndMasterDetail,
    /// Navigate in place inside the focused pane unless `OpenHint::NewTab` or `OpenHint::InSplit` is used.
    InPlace,
}

/// Caller intent when opening a destination from a pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenHint {
    #[default]
    Auto,
    NewTab,
    InSplit,
    ReplacePane,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTab {
    pub id: u64,
    pub pinned: bool,
    pub route: WorkspaceRoute,
}

/// Pure, UI-agnostic workspace navigation state: structural hierarchy, tabs, split panes,
/// and per-pane `Alt+Left` / `Alt+Right` jump history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceState {
    next_tab_id: u64,
    pub open_behavior: OpenBehavior,
    pub tabs: Vec<WorkspaceTab>,
    pub primary_tab_id: u64,
    pub secondary_tab_id: Option<u64>,
    pub focused_pane: PaneSlot,
    #[serde(default)]
    primary_back: Vec<WorkspaceRoute>,
    #[serde(default)]
    primary_forward: Vec<WorkspaceRoute>,
    #[serde(default)]
    secondary_back: Vec<WorkspaceRoute>,
    #[serde(default)]
    secondary_forward: Vec<WorkspaceRoute>,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceState {
    pub fn new() -> Self {
        Self {
            next_tab_id: 2,
            open_behavior: OpenBehavior::SmartTabsAndMasterDetail,
            tabs: vec![WorkspaceTab {
                id: 1,
                pinned: true,
                route: WorkspaceRoute::Overview,
            }],
            primary_tab_id: 1,
            secondary_tab_id: None,
            focused_pane: PaneSlot::Primary,
            primary_back: Vec::new(),
            primary_forward: Vec::new(),
            secondary_back: Vec::new(),
            secondary_forward: Vec::new(),
        }
    }

    /// Reset to a clean pinned `Overview` tab (e.g. when switching crawl runs or starting a new crawl).
    pub fn reset_to_overview(&mut self) {
        let behavior = self.open_behavior;
        *self = Self::new();
        self.open_behavior = behavior;
    }

    pub const fn overview_tab_id(&self) -> u64 {
        1
    }

    pub const fn is_split(&self) -> bool {
        self.secondary_tab_id.is_some()
    }

    pub fn tab(&self, tab_id: u64) -> Option<&WorkspaceTab> {
        self.tabs.iter().find(|t| t.id == tab_id)
    }

    pub fn tab_mut(&mut self, tab_id: u64) -> Option<&mut WorkspaceTab> {
        self.tabs.iter_mut().find(|t| t.id == tab_id)
    }

    pub fn pane_tab_id(&self, pane: PaneSlot) -> Option<u64> {
        match pane {
            PaneSlot::Primary => Some(self.primary_tab_id),
            PaneSlot::Secondary => self.secondary_tab_id,
        }
    }

    pub fn pane_route(&self, pane: PaneSlot) -> Option<&WorkspaceRoute> {
        let id = self.pane_tab_id(pane)?;
        self.tab(id).map(|t| &t.route)
    }

    pub fn focused_route(&self) -> &WorkspaceRoute {
        self.pane_route(self.focused_pane)
            .or_else(|| self.pane_route(PaneSlot::Primary))
            .unwrap_or(&self.tabs[0].route)
    }

    pub fn focus_pane(&mut self, pane: PaneSlot) {
        if pane == PaneSlot::Secondary && self.secondary_tab_id.is_none() {
            self.focused_pane = PaneSlot::Primary;
        } else {
            self.focused_pane = pane;
        }
    }

    /// Focus an existing tab inside the currently focused pane.
    pub fn select_tab(&mut self, tab_id: u64) {
        if self.tab(tab_id).is_none() {
            return;
        }
        // If the tab is already displayed in the other split pane, simply move focus to that pane
        // instead of duplicating the exact same tab in both panes.
        if self.is_split() {
            if self.primary_tab_id == tab_id {
                self.focused_pane = PaneSlot::Primary;
                return;
            }
            if self.secondary_tab_id == Some(tab_id) {
                self.focused_pane = PaneSlot::Secondary;
                return;
            }
        }
        if let Some(target) = self.tab(tab_id).map(|t| t.route.clone()) {
            self.record_jump(self.focused_pane, &target);
        }
        self.assign_pane_tab(self.focused_pane, tab_id);
    }

    pub fn can_go_back(&self, pane: PaneSlot) -> bool {
        !self.back_stack(pane).is_empty()
    }

    pub fn can_go_forward(&self, pane: PaneSlot) -> bool {
        !self.forward_stack(pane).is_empty()
    }

    /// IDE-style Back navigation (`Alt+Left`) inside `pane`.
    pub fn go_back(&mut self, pane: PaneSlot) -> bool {
        let Some(prev) = self.back_stack_mut(pane).pop() else {
            return false;
        };
        if let Some(cur) = self.pane_route(pane).cloned() {
            let fwd = self.forward_stack_mut(pane);
            fwd.push(cur);
            if fwd.len() > MAX_JUMP_HISTORY {
                fwd.remove(0);
            }
        }
        self.apply_history_route(pane, prev);
        true
    }

    /// IDE-style Forward navigation (`Alt+Right`) inside `pane`.
    pub fn go_forward(&mut self, pane: PaneSlot) -> bool {
        let Some(next) = self.forward_stack_mut(pane).pop() else {
            return false;
        };
        if let Some(cur) = self.pane_route(pane).cloned() {
            let back = self.back_stack_mut(pane);
            back.push(cur);
            if back.len() > MAX_JUMP_HISTORY {
                back.remove(0);
            }
        }
        self.apply_history_route(pane, next);
        true
    }

    fn back_stack(&self, pane: PaneSlot) -> &Vec<WorkspaceRoute> {
        match pane {
            PaneSlot::Primary => &self.primary_back,
            PaneSlot::Secondary => &self.secondary_back,
        }
    }

    fn forward_stack(&self, pane: PaneSlot) -> &Vec<WorkspaceRoute> {
        match pane {
            PaneSlot::Primary => &self.primary_forward,
            PaneSlot::Secondary => &self.secondary_forward,
        }
    }

    fn back_stack_mut(&mut self, pane: PaneSlot) -> &mut Vec<WorkspaceRoute> {
        match pane {
            PaneSlot::Primary => &mut self.primary_back,
            PaneSlot::Secondary => &mut self.secondary_back,
        }
    }

    fn forward_stack_mut(&mut self, pane: PaneSlot) -> &mut Vec<WorkspaceRoute> {
        match pane {
            PaneSlot::Primary => &mut self.primary_forward,
            PaneSlot::Secondary => &mut self.secondary_forward,
        }
    }

    fn record_jump(&mut self, pane: PaneSlot, next: &WorkspaceRoute) {
        let Some(cur) = self.pane_route(pane).cloned() else {
            return;
        };
        if cur.identity_key() == next.identity_key() {
            return;
        }
        let back = self.back_stack_mut(pane);
        if back
            .last()
            .is_none_or(|last| last.identity_key() != cur.identity_key())
        {
            back.push(cur);
            if back.len() > MAX_JUMP_HISTORY {
                back.remove(0);
            }
        }
        self.forward_stack_mut(pane).clear();
    }

    fn apply_history_route(&mut self, pane: PaneSlot, target: WorkspaceRoute) {
        if target == WorkspaceRoute::Overview {
            self.assign_pane_tab(pane, self.overview_tab_id());
            self.focused_pane = pane;
            return;
        }
        let key = target.identity_key();
        if let Some(existing) = self
            .tabs
            .iter_mut()
            .find(|t| t.route.identity_key() == key)
        {
            existing.route = target;
            let id = existing.id;
            self.assign_pane_tab(pane, id);
            self.focused_pane = pane;
            return;
        }
        let id = self.replace_pane_route(pane, target);
        self.assign_pane_tab(pane, id);
        self.focused_pane = pane;
    }

    /// Open a route originating from `source_pane` according to `hint` and `self.open_behavior`.
    pub fn open_from_pane(
        &mut self,
        source_pane: PaneSlot,
        mut route: WorkspaceRoute,
        hint: OpenHint,
    ) -> u64 {
        if route == WorkspaceRoute::Overview {
            let target_pane = match hint {
                OpenHint::InSplit => {
                    self.record_jump(PaneSlot::Secondary, &route);
                    self.secondary_tab_id = Some(self.overview_tab_id());
                    self.focused_pane = PaneSlot::Secondary;
                    return self.overview_tab_id();
                }
                _ => source_pane,
            };
            self.record_jump(target_pane, &route);
            self.assign_pane_tab(target_pane, self.overview_tab_id());
            self.focused_pane = target_pane;
            return self.overview_tab_id();
        }

        // Preserve optional `via_url` when walking from one Page to another Page inside the same pane
        // (skip for `InSplit`, where the origin page stays visible right beside it).
        let source_is_page = matches!(
            self.pane_route(source_pane),
            Some(WorkspaceRoute::Page { .. })
        );
        if hint != OpenHint::InSplit
            && source_is_page
            && let Some(WorkspaceRoute::Page {
                url: prev_url,
                page_id: prev_id,
                ..
            }) = self.pane_route(source_pane).cloned()
            && let WorkspaceRoute::Page {
                page_id: next_id,
                via_url,
                ..
            } = &mut route
            && *next_id != prev_id
            && via_url.is_none()
        {
            *via_url = Some(prev_url);
        }

        match hint {
            OpenHint::InSplit => {
                let target_pane = if !self.is_split() {
                    PaneSlot::Secondary
                } else {
                    source_pane.other()
                };
                self.record_jump(target_pane, &route);
                let tab_id = self.upsert_tab(route, false);
                self.assign_pane_tab(target_pane, tab_id);
                self.focused_pane = target_pane;
                tab_id
            }
            OpenHint::NewTab => {
                self.record_jump(source_pane, &route);
                let tab_id = self.upsert_tab(route, false);
                self.assign_pane_tab(source_pane, tab_id);
                self.focused_pane = source_pane;
                tab_id
            }
            OpenHint::ReplacePane => {
                self.record_jump(source_pane, &route);
                let tab_id = self.replace_pane_route(source_pane, route);
                self.focused_pane = source_pane;
                tab_id
            }
            OpenHint::Auto => match self.open_behavior {
                OpenBehavior::InPlace => {
                    self.record_jump(source_pane, &route);
                    let tab_id = self.replace_pane_route(source_pane, route);
                    self.focused_pane = source_pane;
                    tab_id
                }
                OpenBehavior::SmartTabsAndMasterDetail => {
                    let source_is_container = self
                        .pane_route(source_pane)
                        .is_some_and(WorkspaceRoute::is_container);

                    // Master-Detail Split: clicking a Page from a container in Primary updates Secondary.
                    if self.is_split()
                        && source_pane == PaneSlot::Primary
                        && source_is_container
                        && matches!(route, WorkspaceRoute::Page { .. })
                    {
                        self.record_jump(PaneSlot::Secondary, &route);
                        let tab_id = self.upsert_tab(route, false);
                        self.assign_pane_tab(PaneSlot::Secondary, tab_id);
                        self.focused_pane = PaneSlot::Secondary;
                        return tab_id;
                    }

                    // Walking an internal link from Page -> Page updates the current page tab cleanly
                    // without spawning an unbounded trail of browser-style tabs.
                    if source_is_page && matches!(route, WorkspaceRoute::Page { .. }) {
                        self.record_jump(source_pane, &route);
                        let tab_id = self.replace_pane_route(source_pane, route);
                        self.focused_pane = source_pane;
                        return tab_id;
                    }

                    self.record_jump(source_pane, &route);
                    let tab_id = self.upsert_tab(route, false);
                    self.assign_pane_tab(source_pane, tab_id);
                    self.focused_pane = source_pane;
                    tab_id
                }
            },
        }
    }

    /// Step up one structural hierarchy level inside `pane` (`Page -> Template -> Overview`).
    /// Returns `true` if navigation occurred, `false` if already at `Overview`.
    pub fn go_up(&mut self, pane: PaneSlot) -> bool {
        let Some(parent) = self.pane_route(pane).and_then(WorkspaceRoute::parent) else {
            return false;
        };
        self.navigate_to_crumb(pane, parent);
        true
    }

    /// Jump directly to a structural ancestor breadcrumb inside `pane`.
    /// Reuses an existing tab for that route if one is open, or steps the current non-pinned tab.
    pub fn navigate_to_crumb(&mut self, pane: PaneSlot, target: WorkspaceRoute) {
        self.record_jump(pane, &target);
        if target == WorkspaceRoute::Overview {
            self.assign_pane_tab(pane, self.overview_tab_id());
            self.focused_pane = pane;
            return;
        }
        let key = target.identity_key();
        if let Some(existing) = self
            .tabs
            .iter_mut()
            .find(|t| t.route.identity_key() == key)
        {
            if let WorkspaceRoute::Hub { focus: Some(_), .. } = &target {
                existing.route = target;
            }
            let id = existing.id;
            self.assign_pane_tab(pane, id);
            self.focused_pane = pane;
            return;
        }
        self.replace_pane_route(pane, target);
        self.focused_pane = pane;
    }

    /// Update the active `PageSection` (`Overview` / `Content` / `Schema` / `Inlinks` / `Outlinks` / `History`) for a `Page` in `pane`.
    pub fn set_page_section(&mut self, pane: PaneSlot, new_section: PageSection) {
        let Some(tab_id) = self.pane_tab_id(pane) else {
            return;
        };
        if let Some(tab) = self.tab_mut(tab_id)
            && let WorkspaceRoute::Page { section, .. } = &mut tab.route
        {
            *section = new_section;
        }
    }

    /// Update or clear the active `focus` filter for a `Hub` displayed in `pane`.
    pub fn set_hub_focus(&mut self, pane: PaneSlot, new_focus: Option<String>) {
        let Some(tab_id) = self.pane_tab_id(pane) else {
            return;
        };
        if let Some(tab) = self.tab_mut(tab_id)
            && let WorkspaceRoute::Hub { focus, .. } = &mut tab.route
        {
            *focus = new_focus;
        }
    }

    /// Close a non-pinned tab cleanly, falling back to an adjacent tab or `Overview`.
    pub fn close_tab(&mut self, tab_id: u64) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        if self.tabs[pos].pinned {
            return false;
        }
        self.tabs.remove(pos);

        let fallback = self
            .tabs
            .get(pos)
            .or_else(|| pos.checked_sub(1).and_then(|i| self.tabs.get(i)))
            .map(|t| t.id)
            .unwrap_or(self.overview_tab_id());

        if self.primary_tab_id == tab_id {
            self.primary_tab_id = fallback;
        }
        if self.secondary_tab_id == Some(tab_id) {
            // Find another open tab not shown in primary, or close split cleanly.
            let next_sec = self
                .tabs
                .iter()
                .rev()
                .find(|t| t.id != self.primary_tab_id)
                .map(|t| t.id);
            self.secondary_tab_id = next_sec;
            if self.secondary_tab_id.is_none() {
                self.focused_pane = PaneSlot::Primary;
            }
        }
        true
    }

    /// Toggle Split View on/off. When opening split, chooses another open tab or `fallback_route`.
    pub fn toggle_split(&mut self, fallback_route: Option<WorkspaceRoute>) {
        if self.is_split() {
            self.close_split();
            return;
        }
        let sec_id = if let Some(other) = self
            .tabs
            .iter()
            .rev()
            .find(|t| t.id != self.primary_tab_id)
            .map(|t| t.id)
        {
            other
        } else if let Some(route) = fallback_route {
            self.upsert_tab(route, false)
        } else if self.primary_tab_id != self.overview_tab_id() {
            self.overview_tab_id()
        } else {
            // Duplicate Overview into a secondary slot so the user can immediately pick a second target.
            self.overview_tab_id()
        };
        self.secondary_tab_id = Some(sec_id);
        self.focused_pane = PaneSlot::Secondary;
    }

    pub fn close_split(&mut self) {
        self.secondary_tab_id = None;
        self.focused_pane = PaneSlot::Primary;
    }

    /// Swap Primary (left) and Secondary (right) split panes.
    pub fn swap_panes(&mut self) {
        if let Some(sec) = self.secondary_tab_id {
            let old_pri = self.primary_tab_id;
            self.primary_tab_id = sec;
            self.secondary_tab_id = Some(old_pri);
            self.focused_pane = self.focused_pane.other();
        }
    }

    /// All currently referenced `page_id`s across active tabs (useful for cache warming).
    pub fn open_page_ids(&self) -> Vec<i64> {
        let mut ids = Vec::new();
        for tab in &self.tabs {
            if let Some(pid) = tab.route.page_id()
                && !ids.contains(&pid)
            {
                ids.push(pid);
            }
        }
        ids
    }

    fn assign_pane_tab(&mut self, pane: PaneSlot, tab_id: u64) {
        match pane {
            PaneSlot::Primary => self.primary_tab_id = tab_id,
            PaneSlot::Secondary => self.secondary_tab_id = Some(tab_id),
        }
    }

    fn replace_pane_route(&mut self, pane: PaneSlot, route: WorkspaceRoute) -> u64 {
        let Some(cur_id) = self.pane_tab_id(pane) else {
            let id = self.upsert_tab(route, false);
            self.assign_pane_tab(pane, id);
            return id;
        };
        let is_pinned = self.tab(cur_id).is_some_and(|t| t.pinned);
        let shared_with_other = self.pane_tab_id(pane.other()) == Some(cur_id);
        if is_pinned || shared_with_other {
            // Never mutate pinned Overview or a tab simultaneously displayed in the opposite pane.
            let id = self.upsert_tab(route, false);
            self.assign_pane_tab(pane, id);
            return id;
        }
        if let Some(tab) = self.tab_mut(cur_id) {
            tab.route = route;
        }
        cur_id
    }

    fn upsert_tab(&mut self, route: WorkspaceRoute, force_new: bool) -> u64 {
        if !force_new {
            let key = route.identity_key();
            if let Some(existing) = self
                .tabs
                .iter_mut()
                .find(|t| t.route.identity_key() == key)
            {
                match (&existing.route, &route) {
                    (WorkspaceRoute::Hub { .. }, WorkspaceRoute::Hub { focus: None, .. }) => {
                        // Keep the open hub's current focus when reopening the hub without a specific focus.
                    }
                    _ => {
                        existing.route = route;
                    }
                }
                return existing.id;
            }
        }
        self.evict_if_full();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(WorkspaceTab {
            id,
            pinned: false,
            route,
        });
        id
    }

    fn evict_if_full(&mut self) {
        while self.tabs.len() >= MAX_WORKSPACE_TABS {
            let protected_primary = self.primary_tab_id;
            let protected_secondary = self.secondary_tab_id;
            if let Some(idx) = self.tabs.iter().position(|t| {
                !t.pinned
                    && t.id != protected_primary
                    && Some(t.id) != protected_secondary
            }) {
                self.tabs.remove(idx);
            } else {
                break;
            }
        }
    }
}

/// Pure comparison delta between two pages open side-by-side in Split View (`right - left`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageComparisonDelta {
    pub left_run_id: i64,
    pub right_run_id: i64,
    pub left_url: String,
    pub right_url: String,
    pub left_ttfb_ms: u64,
    pub right_ttfb_ms: u64,
    pub ttfb_diff_ms: i64,
    pub left_words: u32,
    pub right_words: u32,
    pub word_diff: i64,
    pub left_depth: u32,
    pub right_depth: u32,
    pub depth_diff: i32,
    pub left_inlinks: usize,
    pub right_inlinks: usize,
    pub inlinks_diff: isize,
    pub left_outlinks: usize,
    pub right_outlinks: usize,
    pub outlinks_diff: isize,
    pub left_issues: usize,
    pub right_issues: usize,
    pub issues_diff: isize,
    pub left_gsc_clicks: Option<u64>,
    pub right_gsc_clicks: Option<u64>,
}

impl PageComparisonDelta {
    pub fn compute(left: &PageInspectorData, right: &PageInspectorData) -> Self {
        Self {
            left_run_id: left.run_id,
            right_run_id: right.run_id,
            left_url: left.row.url.clone(),
            right_url: right.row.url.clone(),
            left_ttfb_ms: left.row.response_time_ms,
            right_ttfb_ms: right.row.response_time_ms,
            ttfb_diff_ms: right.row.response_time_ms as i64 - left.row.response_time_ms as i64,
            left_words: left.row.word_count,
            right_words: right.row.word_count,
            word_diff: i64::from(right.row.word_count) - i64::from(left.row.word_count),
            left_depth: left.row.depth,
            right_depth: right.row.depth,
            depth_diff: right.row.depth as i32 - left.row.depth as i32,
            left_inlinks: left.inlinks.len(),
            right_inlinks: right.inlinks.len(),
            inlinks_diff: right.inlinks.len() as isize - left.inlinks.len() as isize,
            left_outlinks: left.outlinks.len(),
            right_outlinks: right.outlinks.len(),
            outlinks_diff: right.outlinks.len() as isize - left.outlinks.len() as isize,
            left_issues: left.issues.len(),
            right_issues: right.issues.len(),
            issues_diff: right.issues.len() as isize - left.issues.len() as isize,
            left_gsc_clicks: left.overlay.as_ref().and_then(|o| o.gsc_clicks_28d),
            right_gsc_clicks: right.overlay.as_ref().and_then(|o| o.gsc_clicks_28d),
        }
    }
}

pub fn short_url_path(url: &str) -> String {
    url.find("://")
        .and_then(|i| url[i + 3..].find('/').map(|j| url[i + 3 + j..].to_owned()))
        .unwrap_or_else(|| url.to_owned())
}

/// Extract clean domain/host label from a crawl start URL (e.g. `https://example.com/` -> `example.com`).
pub fn short_host_label(url: &str) -> String {
    let rest = url
        .find("://")
        .map(|i| &url[i + 3..])
        .unwrap_or(url);
    rest.split('/')
        .next()
        .unwrap_or(rest)
        .trim_end_matches('/')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PageRow;

    fn sample_page(id: i64, tpl: &str, path: &str) -> WorkspaceRoute {
        WorkspaceRoute::Page {
            page_id: id,
            run_id: Some(1),
            template_id: tpl.to_owned(),
            url: format!("https://example.test{path}"),
            status_code: 200,
            section: PageSection::Overview,
            via_url: None,
        }
    }

    #[test]
    fn structural_path_and_up_level_walk_always_follow_site_hierarchy() {
        let page = sample_page(42, "/software/*", "/software/rustfs");
        let path = page.structural_path();
        assert_eq!(path.len(), 3);
        assert_eq!(path[0].label, "Site Summary");
        assert_eq!(path[1].label, "Template: /software/*");
        assert_eq!(path[2].label, "/software/rustfs");
        assert!(path[2].is_current);

        let mut ws = WorkspaceState::new();
        // Jump straight from Overview to Page (e.g. from Attention & Outliers)
        ws.open_from_pane(PaneSlot::Primary, page, OpenHint::Auto);
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(ws.focused_route().level(), 2);

        // First Up goes to its structural parent Template (NOT back to Overview!)
        assert!(ws.go_up(PaneSlot::Primary));
        assert_eq!(
            ws.pane_route(PaneSlot::Primary),
            Some(&WorkspaceRoute::Template {
                template_id: "/software/*".to_owned()
            })
        );
        // Should not have created an extra duplicate tab
        assert_eq!(ws.tabs.len(), 2);

        // Second Up returns to pinned Overview
        assert!(ws.go_up(PaneSlot::Primary));
        assert_eq!(ws.pane_route(PaneSlot::Primary), Some(&WorkspaceRoute::Overview));
        assert!(!ws.go_up(PaneSlot::Primary));
    }

    #[test]
    fn tabs_deduplicate_evict_cleanly_and_never_close_pinned_overview() {
        let mut ws = WorkspaceState::new();
        let t1 = ws.open_from_pane(
            PaneSlot::Primary,
            sample_page(1, "/software/*", "/software/a"),
            OpenHint::Auto,
        );
        let t1_again = ws.open_from_pane(
            PaneSlot::Primary,
            sample_page(1, "/software/*", "/software/a"),
            OpenHint::Auto,
        );
        assert_eq!(t1, t1_again);
        assert_eq!(ws.tabs.len(), 2);

        // Cannot close pinned Overview tab
        assert!(!ws.close_tab(ws.overview_tab_id()));
        assert_eq!(ws.tabs.len(), 2);

        // Opening beyond MAX_WORKSPACE_TABS evicts oldest inactive non-pinned tab cleanly
        for i in 2..=14 {
            ws.open_from_pane(
                PaneSlot::Primary,
                sample_page(i, "/software/*", &format!("/software/p-{i}")),
                OpenHint::NewTab,
            );
        }
        assert_eq!(ws.tabs.len(), MAX_WORKSPACE_TABS);
        assert!(ws.tab(ws.overview_tab_id()).is_some());
    }

    #[test]
    fn master_detail_split_routes_primary_clicks_to_secondary_and_swaps_cleanly() {
        let mut ws = WorkspaceState::new();
        let page_a = sample_page(10, "/software/*", "/software/rustfs");
        let page_b = sample_page(11, "/software/*", "/software/nextcloud");

        // Open Page A in Split while Overview stays in Primary
        ws.open_from_pane(PaneSlot::Primary, page_a.clone(), OpenHint::InSplit);
        assert!(ws.is_split());
        assert_eq!(ws.pane_route(PaneSlot::Primary), Some(&WorkspaceRoute::Overview));
        assert_eq!(ws.pane_route(PaneSlot::Secondary).and_then(WorkspaceRoute::page_id), Some(10));

        // Clicking Page B from Overview in Primary updates Secondary (Master-Detail!)
        ws.open_from_pane(PaneSlot::Primary, page_b, OpenHint::Auto);
        assert_eq!(ws.pane_route(PaneSlot::Primary), Some(&WorkspaceRoute::Overview));
        assert_eq!(ws.pane_route(PaneSlot::Secondary).and_then(WorkspaceRoute::page_id), Some(11));

        // Swap panes
        ws.swap_panes();
        assert_eq!(ws.pane_route(PaneSlot::Primary).and_then(WorkspaceRoute::page_id), Some(11));
        assert_eq!(ws.pane_route(PaneSlot::Secondary), Some(&WorkspaceRoute::Overview));

        // Close split cleanly
        ws.close_split();
        assert!(!ws.is_split());
        assert_eq!(ws.focused_pane, PaneSlot::Primary);
    }

    #[test]
    fn in_place_policy_switches_behavior_without_touching_ui_code() {
        let mut ws = WorkspaceState::new();
        ws.open_behavior = OpenBehavior::InPlace;

        ws.open_from_pane(
            PaneSlot::Primary,
            sample_page(1, "/software/*", "/software/a"),
            OpenHint::Auto,
        );
        ws.open_from_pane(
            PaneSlot::Primary,
            sample_page(2, "/software/*", "/software/b"),
            OpenHint::Auto,
        );
        // Only Overview + 1 working tab instead of spawning extra tabs
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(ws.pane_route(PaneSlot::Primary).and_then(WorkspaceRoute::page_id), Some(2));
        if let Some(WorkspaceRoute::Page { via_url, .. }) = ws.pane_route(PaneSlot::Primary) {
            assert_eq!(via_url.as_deref(), Some("https://example.test/software/a"));
        } else {
            panic!("expected Page route");
        }
    }

    #[test]
    fn alt_back_and_forward_navigation_replays_per_pane_jump_trail() {
        let mut ws = WorkspaceState::new();
        assert!(!ws.can_go_back(PaneSlot::Primary));
        assert!(!ws.can_go_forward(PaneSlot::Primary));

        // Overview -> Page 10 -> Page 11 -> Up to Template
        ws.open_from_pane(
            PaneSlot::Primary,
            sample_page(10, "/software/*", "/software/a"),
            OpenHint::Auto,
        );
        ws.open_from_pane(
            PaneSlot::Primary,
            sample_page(11, "/software/*", "/software/b"),
            OpenHint::Auto,
        );
        ws.go_up(PaneSlot::Primary);
        assert!(matches!(
            ws.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Template { .. })
        ));

        // Alt+Left steps back: Template -> Page 11 -> Page 10 -> Overview
        assert!(ws.go_back(PaneSlot::Primary));
        assert_eq!(ws.pane_route(PaneSlot::Primary).and_then(WorkspaceRoute::page_id), Some(11));
        assert!(ws.go_back(PaneSlot::Primary));
        assert_eq!(ws.pane_route(PaneSlot::Primary).and_then(WorkspaceRoute::page_id), Some(10));
        assert!(ws.go_back(PaneSlot::Primary));
        assert_eq!(ws.pane_route(PaneSlot::Primary), Some(&WorkspaceRoute::Overview));
        assert!(!ws.go_back(PaneSlot::Primary));

        // Alt+Right steps forward: Overview -> Page 10 -> Page 11
        assert!(ws.go_forward(PaneSlot::Primary));
        assert_eq!(ws.pane_route(PaneSlot::Primary).and_then(WorkspaceRoute::page_id), Some(10));
        assert!(ws.go_forward(PaneSlot::Primary));
        assert_eq!(ws.pane_route(PaneSlot::Primary).and_then(WorkspaceRoute::page_id), Some(11));
    }

    #[test]
    fn page_comparison_delta_computes_exact_signed_differences() {
        let make = |id: i64, ms: u64, words: u32, depth: u32| PageInspectorData {
            run_id: 1,
            fetched_at_unix_ms: 1_765_000_000_000,
            row: PageRow {
                id,
                url: format!("https://example.test/p/{id}"),
                final_url: format!("https://example.test/p/{id}"),
                status_code: 200,
                depth,
                title: Some(format!("Page {id}")),
                h1: Some(format!("Page {id}")),
                word_count: words,
                internal_links_count: 10,
                external_links_count: 2,
                redirect_hops: 0,
                issues_count: 0,
                critical_count: 0,
                response_time_ms: ms,
                overlay: None,
            },
            meta_description: None,
            canonical_url: None,
            robots_meta: None,
            content_type: None,
            heading_count: 4,
            images_count: 2,
            images_missing_alt: 0,
            json_ld_types: Vec::new(),
            raw_html_sha256: None,
            has_raw_snapshot: false,
            issues: Vec::new(),
            redirect_chain: Vec::new(),
            outlinks: Vec::new(),
            outlink_statuses: Default::default(),
            inlinks: Vec::new(),
            overlay: None,
        };

        let left = make(1, 1767, 1240, 1);
        let right = make(2, 1509, 980, 2);
        let delta = PageComparisonDelta::compute(&left, &right);
        assert_eq!(delta.ttfb_diff_ms, -258);
        assert_eq!(delta.word_diff, -260);
        assert_eq!(delta.depth_diff, 1);
    }

    #[test]
    fn crawl_hub_routes_reuse_tabs_update_focus_walk_up_and_support_master_detail_split() {
        assert_eq!(CrawlHub::all().len(), 5);
        assert_eq!(CrawlHub::Architecture.label(), "Architecture & Depth");
        assert_eq!(CrawlHub::Architecture.short_label(), "Architecture");
        assert_eq!(CrawlHub::Templates.label(), "Templates");
        assert_eq!(CrawlHub::Templates.short_label(), "Templates");
        assert_eq!(CrawlHub::Issues.label(), "Issues & Causes");
        assert_eq!(CrawlHub::Issues.short_label(), "Issues");
        assert_eq!(CrawlHub::Outliers.label(), "Outliers & Triage");
        assert_eq!(CrawlHub::Outliers.short_label(), "Outliers");
        assert_eq!(CrawlHub::Signals.label(), "Performance & Links");
        assert_eq!(CrawlHub::Signals.short_label(), "Signals");

        let hub_d1 = WorkspaceRoute::Hub {
            hub: CrawlHub::Architecture,
            focus: Some("D1".to_owned()),
        };
        assert_eq!(hub_d1.identity_key(), "hub:architecture");
        assert_eq!(hub_d1.level(), 1);
        assert!(hub_d1.is_container());
        assert_eq!(hub_d1.parent(), Some(WorkspaceRoute::Overview));
        assert_eq!(hub_d1.tab_title(), "Architecture & Depth");
        assert_eq!(hub_d1.hub(), Some(CrawlHub::Architecture));
        assert_eq!(hub_d1.page_id(), None);
        assert_eq!(hub_d1.template_id(), None);

        let path = hub_d1.structural_path();
        assert_eq!(path.len(), 2);
        assert_eq!(path[0].label, "Site Summary");
        assert_eq!(path[0].target, WorkspaceRoute::Overview);
        assert!(!path[0].is_current);
        assert_eq!(path[1].label, "Architecture & Depth");
        assert!(path[1].is_current);

        // Every hub produces a distinct lowercase identity key.
        assert_eq!(
            WorkspaceRoute::Hub {
                hub: CrawlHub::Templates,
                focus: None,
            }
            .identity_key(),
            "hub:templates"
        );
        assert_eq!(
            WorkspaceRoute::Hub {
                hub: CrawlHub::Issues,
                focus: None,
            }
            .identity_key(),
            "hub:issues"
        );
        assert_eq!(
            WorkspaceRoute::Hub {
                hub: CrawlHub::Outliers,
                focus: None,
            }
            .identity_key(),
            "hub:outliers"
        );
        assert_eq!(
            WorkspaceRoute::Hub {
                hub: CrawlHub::Signals,
                focus: None,
            }
            .identity_key(),
            "hub:signals"
        );

        let mut ws = WorkspaceState::new();
        let tab_arch = ws.open_from_pane(PaneSlot::Primary, hub_d1, OpenHint::Auto);
        assert_eq!(ws.tabs.len(), 2);

        // Reopening Architecture with focus="D2" reuses the existing tab and updates focus in-place.
        let tab_arch_d2 = ws.open_from_pane(
            PaneSlot::Primary,
            WorkspaceRoute::Hub {
                hub: CrawlHub::Architecture,
                focus: Some("D2".to_owned()),
            },
            OpenHint::Auto,
        );
        assert_eq!(tab_arch_d2, tab_arch);
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(
            ws.pane_route(PaneSlot::Primary),
            Some(&WorkspaceRoute::Hub {
                hub: CrawlHub::Architecture,
                focus: Some("D2".to_owned()),
            })
        );

        // Reopening Architecture without an explicit focus preserves the active "D2" focus.
        let tab_arch_keep = ws.open_from_pane(
            PaneSlot::Primary,
            WorkspaceRoute::Hub {
                hub: CrawlHub::Architecture,
                focus: None,
            },
            OpenHint::Auto,
        );
        assert_eq!(tab_arch_keep, tab_arch);
        assert_eq!(
            ws.pane_route(PaneSlot::Primary),
            Some(&WorkspaceRoute::Hub {
                hub: CrawlHub::Architecture,
                focus: Some("D2".to_owned()),
            })
        );

        // Explicit focus clearing works in-place.
        ws.set_hub_focus(PaneSlot::Primary, None);
        assert_eq!(
            ws.pane_route(PaneSlot::Primary),
            Some(&WorkspaceRoute::Hub {
                hub: CrawlHub::Architecture,
                focus: None,
            })
        );

        // Master-Detail split: Hub stays on the left (Primary) while clicked Pages update Secondary.
        let page_a = sample_page(10, "/software/*", "/software/a");
        let page_b = sample_page(11, "/software/*", "/software/b");
        ws.open_from_pane(PaneSlot::Primary, page_a, OpenHint::InSplit);
        assert!(ws.is_split());
        assert_eq!(
            ws.pane_route(PaneSlot::Primary).and_then(WorkspaceRoute::hub),
            Some(CrawlHub::Architecture)
        );
        assert_eq!(
            ws.pane_route(PaneSlot::Secondary).and_then(WorkspaceRoute::page_id),
            Some(10)
        );

        ws.open_from_pane(PaneSlot::Primary, page_b, OpenHint::Auto);
        assert_eq!(
            ws.pane_route(PaneSlot::Primary).and_then(WorkspaceRoute::hub),
            Some(CrawlHub::Architecture)
        );
        assert_eq!(
            ws.pane_route(PaneSlot::Secondary).and_then(WorkspaceRoute::page_id),
            Some(11)
        );

        // Going up from a Hub returns cleanly to Overview.
        assert!(ws.go_up(PaneSlot::Primary));
        assert_eq!(ws.pane_route(PaneSlot::Primary), Some(&WorkspaceRoute::Overview));
    }
}
