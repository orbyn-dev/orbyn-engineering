//! 244px vibrancy navigation sidebar for Orbyn Native thread workspace.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window, div, px,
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
    on_new_thread: Option<ClickCb>,
    on_select_nav: Option<NavCb>,
    on_filter_change: Option<FilterCb>,
    on_select_thread: Option<ThreadCb>,
    on_toggle_settled: Option<SettledCb>,
    on_open_settings: Option<ClickCb>,
    scroll_handle: Option<ScrollHandle>,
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

    pub fn on_new_thread(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_new_thread = Some(Rc::new(f));
        self
    }

    pub fn on_select_nav(
        mut self,
        f: impl Fn(SidebarNavItem, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_nav = Some(Rc::new(f));
        self
    }

    /// Alias for [`Self::on_select_nav`] matching shell/workspace caller conventions.
    pub fn on_nav_select(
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

    pub fn scroll_handle(mut self, handle: ScrollHandle) -> Self {
        self.scroll_handle = Some(handle);
        self
    }

    fn thread_row(&self, t: &SidebarThreadItem, theme: &OrbynThemeContext) -> impl IntoElement {
        let sel = self.state.selected_thread_id.as_ref() == Some(&t.id);
        let c = theme.tokens.colors;
        let sp = theme.tokens.spacing;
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
        let mut row = row_shell(id, theme.tokens.radii.sm, sp.sm).w_full();
        row = row.gap(px(sp.sm)).child(dot(6.0, dot_bg));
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Dark));
        let (c, ty, r, sp) = (
            theme.tokens.colors,
            theme.tokens.typography,
            theme.tokens.radii,
            theme.tokens.spacing,
        );
        let tints = semantic_tints(theme.mode);
        let (hover, border) = (to_gpui_hsla(c.hover), to_gpui_hsla(c.border));
        let muted = to_gpui_hsla(c.ink_muted);

        let default_scroll = window
            .use_keyed_state("orbyn-sidebar-scroll", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let scroll_handle = self.scroll_handle.clone().unwrap_or(default_scroll);

        let kbd = div().px(px(sp.xs)).py(px(1.0)).rounded(px(r.sm));
        let kbd = kbd
            .bg(to_gpui_hsla(c.surface))
            .border_1()
            .border_color(border);
        let kbd = kbd.text_color(muted).text_size(px(ty.micro));
        let kbd = kbd.child(PlatformInfo::current().format_shortcut("K"));
        let mut qj = row_shell("sidebar-quick-jump", r.md, sp.sm).border_1();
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

        let mut new_thread = OrbynButton::new("sidebar-new-thread", "+ New thread")
            .variant(ButtonVariant::Primary)
            .size(ButtonSize::Sm)
            .full_width(true);
        if let Some(f) = self.on_new_thread.as_ref().map(Rc::clone) {
            new_thread = new_thread.on_click(move |e, w, cx| f(e, w, cx));
        }

        let mut nav_list = vstack(sp.xs);
        for item in SidebarNavItem::ALL {
            let id = SharedString::from(format!("sidebar-nav-{}", item.id()));
            let mut row = row_shell(id, r.sm, sp.sm).text_size(px(ty.body));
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

        let mut projects = vstack(sp.md)
            .id("sidebar-projects")
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll_handle);
        for group in &self.state.visible_projects() {
            let hdr = div().px(px(sp.sm)).py(px(sp.xs)).text_size(px(ty.micro));
            let hdr = hdr.font_weight(FontWeight::SEMIBOLD).text_color(muted);
            let mut sec = vstack(sp.xs).child(hdr.child(group.name.clone()));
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

        let footer = div().pt(px(sp.sm)).border_t_1().border_color(border);
        let root = vstack(sp.sm).id("orbyn-sidebar").w(px(SIDEBAR_WIDTH_PX));
        let root = root.h_full().flex_shrink_0().p(px(sp.md));
        let root = root
            .bg(tints.popover_surface)
            .border_r_1()
            .border_color(border);
        root.child(vstack(sp.sm).child(qj).child(new_thread))
            .child(nav_list)
            .child(filter_ctrl)
            .child(projects)
            .child(footer.child(settings))
    }
}
