//! 244px vibrancy navigation sidebar for Orbyn Native thread workspace.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    div, px,
};
use orbyn_native_platform::PlatformInfo;
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, DisclosureRow, OrbynButton, OrbynThemeContext, SegmentOption,
    SegmentedControl, StatusTone, semantic_tints, to_gpui_hsla,
};

/// Canonical fixed width of the left navigation sidebar in logical pixels.
pub const SIDEBAR_WIDTH_PX: f32 = 244.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SidebarNavItem {
    #[default]
    Crew,
    PullRequests,
    Issues,
    Workspace,
}

impl SidebarNavItem {
    pub const ALL: [Self; 4] = [
        Self::Crew,
        Self::PullRequests,
        Self::Issues,
        Self::Workspace,
    ];

    const fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Crew => ("crew", "Crew"),
            Self::PullRequests => ("pull-requests", "Pull requests"),
            Self::Issues => ("issues", "Issues"),
            Self::Workspace => ("workspace", "Workspace"),
        }
    }

    pub const fn id(self) -> &'static str {
        self.meta().0
    }

    pub const fn label(self) -> &'static str {
        self.meta().1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThreadFilter {
    #[default]
    All,
    Active,
}

impl ThreadFilter {
    pub const fn id(self) -> &'static str {
        if matches!(self, Self::All) {
            "all"
        } else {
            "active"
        }
    }

    pub const fn label(self) -> &'static str {
        if matches!(self, Self::All) {
            "All"
        } else {
            "Active"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThreadStatus {
    Working,
    Waiting,
    Done,
    Failed,
    #[default]
    Idle,
}

impl ThreadStatus {
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Working | Self::Waiting)
    }

    pub const fn status_tone(self) -> StatusTone {
        match self {
            Self::Working => StatusTone::Working,
            Self::Waiting => StatusTone::Waiting,
            Self::Done => StatusTone::Done,
            Self::Failed => StatusTone::Failed,
            Self::Idle => StatusTone::Idle,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarThreadItem {
    pub id: SharedString,
    pub title: SharedString,
    pub status: ThreadStatus,
    pub settled: bool,
    pub unread: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGroup {
    pub id: SharedString,
    pub name: SharedString,
    pub threads: Vec<SidebarThreadItem>,
}

/// Pure view-model state for the navigation sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidebarState {
    pub active_nav: SidebarNavItem,
    pub filter: ThreadFilter,
    pub selected_thread_id: Option<SharedString>,
    pub settled_open: bool,
    pub projects: Vec<ProjectGroup>,
}

impl SidebarState {
    pub fn new(projects: Vec<ProjectGroup>) -> Self {
        Self {
            projects,
            ..Self::default()
        }
    }

    /// Excludes settled threads and, when [`ThreadFilter::Active`], keeps only active threads.
    pub fn visible_projects(&self) -> Vec<ProjectGroup> {
        let active_only = self.filter == ThreadFilter::Active;
        self.projects
            .iter()
            .filter_map(|g| {
                let threads: Vec<_> = g
                    .threads
                    .iter()
                    .filter(|t| !t.settled && (!active_only || t.status.is_active()))
                    .cloned()
                    .collect();
                (!threads.is_empty()).then(|| ProjectGroup {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    threads,
                })
            })
            .collect()
    }

    /// Returns all settled threads across every project group.
    pub fn settled_threads(&self) -> Vec<&SidebarThreadItem> {
        self.projects
            .iter()
            .flat_map(|g| g.threads.iter().filter(|t| t.settled))
            .collect()
    }

    pub fn select_thread(&mut self, id: impl Into<SharedString>) {
        self.selected_thread_id = Some(id.into());
    }

    pub fn set_filter(&mut self, filter: ThreadFilter) {
        self.filter = filter;
    }

    pub fn set_nav(&mut self, nav: SidebarNavItem) {
        self.active_nav = nav;
    }

    pub fn toggle_settled(&mut self) -> bool {
        self.settled_open = !self.settled_open;
        self.settled_open
    }
}

type ClickCb = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type NavCb = Rc<dyn Fn(SidebarNavItem, &mut Window, &mut App) + 'static>;
type FilterCb = Rc<dyn Fn(ThreadFilter, &mut Window, &mut App) + 'static>;
type ThreadCb = Rc<dyn Fn(&SharedString, &mut Window, &mut App) + 'static>;
type SettledCb = Rc<dyn Fn(bool, &mut Window, &mut App) + 'static>;

/// 244px vibrancy navigation sidebar view.
#[derive(IntoElement, Default)]
pub struct SidebarView {
    state: SidebarState,
    on_quick_jump: Option<ClickCb>,
    on_select_nav: Option<NavCb>,
    on_filter_change: Option<FilterCb>,
    on_select_thread: Option<ThreadCb>,
    on_toggle_settled: Option<SettledCb>,
    on_open_settings: Option<ClickCb>,
}

impl SidebarView {
    pub fn new(state: SidebarState) -> Self {
        Self {
            state,
            ..Self::default()
        }
    }

    pub fn on_quick_jump(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_quick_jump = Some(Rc::new(f));
        self
    }

    pub fn on_select_nav(
        mut self,
        f: impl Fn(SidebarNavItem, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_nav = Some(Rc::new(f));
        self
    }

    pub fn on_filter_change(
        mut self,
        f: impl Fn(ThreadFilter, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_filter_change = Some(Rc::new(f));
        self
    }

    pub fn on_select_thread(
        mut self,
        f: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_thread = Some(Rc::new(f));
        self
    }

    pub fn on_toggle_settled(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_settled = Some(Rc::new(f));
        self
    }

    pub fn on_open_settings(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_settings = Some(Rc::new(f));
        self
    }
    fn thread_row(&self, t: &SidebarThreadItem, theme: &OrbynThemeContext) -> impl IntoElement {
        let sel = self.state.selected_thread_id.as_ref() == Some(&t.id);
        let c = theme.tokens.colors;
        let (dot_bg, _, _, _) = t.status.status_tone().hs_colors(theme.mode, &c);
        let (hover, tid) = (to_gpui_hsla(c.hover), t.id.clone());
        let fg = to_gpui_hsla(if sel { c.ink } else { c.ink_muted });

        let title = div().flex_1().min_w_0().overflow_hidden();
        let title = title.whitespace_nowrap().text_color(fg);
        let mut title = title.text_size(px(theme.tokens.typography.meta));
        if sel || t.unread {
            title = title.font_weight(FontWeight::MEDIUM);
        }

        let id = SharedString::from(format!("sidebar-thread-{}", t.id));
        let mut row = row_shell(id, theme.tokens.radii.sm, 8.0).w_full();
        row = row.gap(px(8.0)).child(dot(6.0, dot_bg));
        row = row.child(title.child(t.title.clone()));
        if t.unread {
            row = row.child(dot(5.0, semantic_tints(theme.mode).accent));
        }
        row = if sel {
            row.bg(to_gpui_hsla(c.surfaces.sel))
        } else {
            row.hover(move |s| s.bg(hover))
        };
        if let Some(f) = self.on_select_thread.as_ref().map(Rc::clone) {
            row = row.on_click(move |_, w, cx| f(&tid, w, cx));
        }
        row
    }
}

fn dot(sz: f32, bg: Hsla) -> Div {
    let d = div().size(px(sz)).rounded(px(999.0));
    d.flex_shrink_0().bg(bg)
}

fn vstack(gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap))
}

fn row_shell(id: impl Into<ElementId>, r: f32, pad_x: f32) -> Stateful<Div> {
    let el = div().id(id).h(px(30.0)).px(px(pad_x));
    el.rounded(px(r)).flex().items_center().cursor_pointer()
}

impl RenderOnce for SidebarView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Dark));
        let (c, ty, r) = (
            theme.tokens.colors,
            theme.tokens.typography,
            theme.tokens.radii,
        );
        let tints = semantic_tints(theme.mode);
        let (hover, border) = (to_gpui_hsla(c.hover), to_gpui_hsla(c.border));
        let muted = to_gpui_hsla(c.ink_muted);

        let kbd = div().px(px(5.0)).py(px(1.0)).rounded(px(r.sm));
        let kbd = kbd
            .bg(to_gpui_hsla(c.surface))
            .border_1()
            .border_color(border);
        let kbd = kbd.text_color(muted).text_size(px(ty.micro));
        let kbd = kbd.child(PlatformInfo::current().format_shortcut("K"));
        let mut qj = row_shell("sidebar-quick-jump", r.md, 10.0).border_1();
        qj = qj.bg(to_gpui_hsla(c.elevated)).border_color(border);
        qj = qj.justify_between().hover(move |s| s.bg(hover));
        let qj_lbl = div()
            .text_size(px(ty.meta))
            .text_color(muted)
            .child("Quick jump…");
        qj = qj.child(qj_lbl).child(kbd);
        if let Some(f) = self.on_quick_jump.as_ref().map(Rc::clone) {
            qj = qj.on_click(move |e, w, cx| f(e, w, cx));
        }

        let mut nav_list = vstack(2.0);
        for item in SidebarNavItem::ALL {
            let id = SharedString::from(format!("sidebar-nav-{}", item.id()));
            let mut row = row_shell(id, r.sm, 10.0).text_size(px(ty.body));
            row = row.child(item.label());
            row = if item == self.state.active_nav {
                let row = row.bg(to_gpui_hsla(c.surfaces.sel));
                row.font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.ink))
            } else {
                row.text_color(muted).hover(move |s| s.bg(hover))
            };
            if let Some(f) = self.on_select_nav.as_ref().map(Rc::clone) {
                row = row.on_click(move |_, w, cx| f(item, w, cx));
            }
            nav_list = nav_list.child(row);
        }

        let opts = vec![
            SegmentOption::new(ThreadFilter::All.id(), ThreadFilter::All.label()),
            SegmentOption::new(ThreadFilter::Active.id(), ThreadFilter::Active.label()),
        ];
        let mut filter_ctrl =
            SegmentedControl::new("sidebar-thread-filter", opts, self.state.filter.id());
        if let Some(f) = self.on_filter_change.as_ref().map(Rc::clone) {
            filter_ctrl = filter_ctrl.on_select(move |id, w, cx| match id.as_ref() {
                "all" => f(ThreadFilter::All, w, cx),
                "active" => f(ThreadFilter::Active, w, cx),
                _ => {}
            });
        }

        let mut projects = vstack(10.0)
            .id("sidebar-projects")
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for group in &self.state.visible_projects() {
            let hdr = div().px(px(8.0)).py(px(2.0)).text_size(px(ty.micro));
            let hdr = hdr.font_weight(FontWeight::SEMIBOLD).text_color(muted);
            let mut sec = vstack(2.0).child(hdr.child(group.name.clone()));
            for t in &group.threads {
                sec = sec.child(self.thread_row(t, &theme));
            }
            projects = projects.child(sec);
        }

        let settled = self.state.settled_threads();
        if !settled.is_empty() {
            let mut drawer = DisclosureRow::new("sidebar-settled-drawer", "Settled");
            drawer = drawer.count(settled.len()).open(self.state.settled_open);
            if let Some(f) = self.on_toggle_settled.as_ref().map(Rc::clone) {
                drawer = drawer.on_toggle(move |open, _, w, cx| f(open, w, cx));
            }
            for t in settled {
                drawer = drawer.child(self.thread_row(t, &theme));
            }
            projects = projects.child(drawer);
        }

        let mut settings = OrbynButton::new("sidebar-settings", "Settings");
        settings = settings.variant(ButtonVariant::Ghost).size(ButtonSize::Sm);
        settings = settings.full_width(true);
        if let Some(f) = self.on_open_settings.as_ref().map(Rc::clone) {
            settings = settings.on_click(move |e, w, cx| f(e, w, cx));
        }

        let footer = div().pt(px(6.0)).border_t_1().border_color(border);
        let root = vstack(10.0).id("orbyn-sidebar").w(px(SIDEBAR_WIDTH_PX));
        let root = root.h_full().flex_shrink_0().p(px(10.0));
        let root = root
            .bg(tints.popover_surface)
            .border_r_1()
            .border_color(border);
        let root = root.child(qj).child(nav_list).child(filter_ctrl);
        root.child(projects).child(footer.child(settings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state() -> SidebarState {
        let th = |id: &str, status, settled| SidebarThreadItem {
            id: id.into(),
            title: id.into(),
            status,
            settled,
            unread: status == ThreadStatus::Working,
        };
        let grp = |id: &str, threads| ProjectGroup {
            id: id.into(),
            name: id.into(),
            threads,
        };
        let p1 = vec![
            th("t1", ThreadStatus::Working, false),
            th("t2", ThreadStatus::Waiting, false),
            th("t3", ThreadStatus::Done, false),
            th("t4", ThreadStatus::Done, true),
        ];
        let p2 = vec![
            th("t5", ThreadStatus::Idle, false),
            th("t6", ThreadStatus::Failed, true),
        ];
        SidebarState::new(vec![grp("Orbyn", p1), grp("Docs", p2)])
    }

    #[test]
    fn filtering_and_settled_separation() {
        let mut s = sample_state();
        let all = s.visible_projects();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].threads.len(), 3);
        assert_eq!(all[1].threads.len(), 1);
        assert!(all.iter().all(|g| g.threads.iter().all(|t| !t.settled)));
        let settled: Vec<&str> = s.settled_threads().iter().map(|t| t.id.as_ref()).collect();
        assert_eq!(settled, vec!["t4", "t6"]);
        s.set_filter(ThreadFilter::Active);
        let active = s.visible_projects();
        assert_eq!(active.len(), 1);
        let ids: Vec<&str> = active[0].threads.iter().map(|t| t.id.as_ref()).collect();
        assert_eq!(ids, vec!["t1", "t2"]);
    }

    #[test]
    fn selection_nav_status_and_settled_toggle() {
        let mut s = sample_state();
        assert_eq!(s.active_nav, SidebarNavItem::Crew);
        assert!(s.selected_thread_id.is_none() && !s.settled_open);
        s.select_thread("t2");
        assert_eq!(s.selected_thread_id.as_deref(), Some("t2"));
        s.set_nav(SidebarNavItem::PullRequests);
        assert_eq!(
            (s.active_nav.id(), s.active_nav.label()),
            ("pull-requests", "Pull requests")
        );
        assert_eq!(SidebarNavItem::ALL.len(), 4);
        assert!(s.toggle_settled() && s.settled_open && !s.toggle_settled() && !s.settled_open);
        assert!(ThreadStatus::Working.is_active() && ThreadStatus::Waiting.is_active());
        assert!(!ThreadStatus::Done.is_active() && !ThreadStatus::Failed.is_active());
        assert!(!ThreadStatus::Idle.is_active());
        assert_eq!(ThreadStatus::Working.status_tone(), StatusTone::Working);
        assert_eq!(ThreadStatus::Failed.status_tone(), StatusTone::Failed);
    }
}
