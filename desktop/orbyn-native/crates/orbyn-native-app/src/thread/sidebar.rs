//! 244px vibrancy navigation sidebar for Orbyn Native thread workspace.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Svg, Window, div, px, svg,
};
use orbyn_native_platform::PlatformInfo;
use orbyn_native_theme::{RgbaColor, ThemeMode};
use orbyn_native_ui::{
    OrbynThemeContext, SegmentOption, SegmentedControl, StatusTone, semantic_tints, to_gpui_hsla,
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

    const fn meta(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Crew => ("crew", "Crew", "icons/users.svg"),
            Self::PullRequests => (
                "pull-requests",
                "Pull requests",
                "icons/git-pull-request.svg",
            ),
            Self::Issues => ("issues", "Issues", "icons/circle-dot.svg"),
            Self::Workspace => ("workspace", "Workspace", "icons/folder.svg"),
        }
    }

    pub const fn id(self) -> &'static str {
        self.meta().0
    }

    pub const fn label(self) -> &'static str {
        self.meta().1
    }

    pub const fn icon_path(self) -> &'static str {
        self.meta().2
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
        match self {
            Self::All => "all",
            Self::Active => "active",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Active => "Active",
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
        self,
        f: impl Fn(SidebarNavItem, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_nav(f)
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
        let (dot_bg, _, _, _) = t.status.status_tone().hs_colors(theme.mode, &c);
        let (hover, tid) = (to_gpui_hsla(c.hover), t.id.clone());
        let fg = to_gpui_hsla(if sel { c.ink } else { c.text.t2 });

        let mut title = trunc_label(t.title.clone(), 12.0, fg);
        if sel || t.unread {
            title = title.font_weight(FontWeight::MEDIUM);
        }

        let id = SharedString::from(format!("sidebar-thread-{}", t.id));
        let mut row = row_shell(id, 8.0, 9.0).h(px(27.0)).w_full().pl(px(18.0));
        row = row.gap(px(7.0)).child(dot(6.0, dot_bg)).child(title);
        if t.unread {
            row = row.child(dot(5.0, semantic_tints(theme.mode).accent));
        }
        row = if sel {
            row.bg(to_gpui_hsla(c.active))
        } else {
            row.hover(move |s| s.bg(hover))
        };
        if let Some(f) = self.on_select_thread.as_ref().map(Rc::clone) {
            row = row.on_click(move |_, w, cx| f(&tid, w, cx));
        }
        row
    }
}

fn sidebar_surface(mode: ThemeMode) -> Hsla {
    let hex = match mode {
        ThemeMode::Light => 0xf9_f9_fa,
        ThemeMode::Dark => 0x0a_0a_0a,
        ThemeMode::Dim => 0x10_10_10,
    };
    to_gpui_hsla(RgbaColor::from_hex(hex))
}

fn icon(path: &'static str, size_px: f32, color: Hsla) -> Svg {
    svg()
        .path(path)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}

fn trunc_label(text: impl Into<SharedString>, size_px: f32, color: Hsla) -> Div {
    let d = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap();
    d.text_size(px(size_px))
        .text_color(color)
        .child(text.into())
}

fn dot(sz: f32, bg: Hsla) -> Div {
    div().size(px(sz)).rounded(px(999.0)).flex_shrink_0().bg(bg)
}

fn vstack(gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap))
}

fn hrow(gap: f32) -> Div {
    div().flex().items_center().gap(px(gap))
}

fn row_shell(id: impl Into<ElementId>, r: f32, pad_x: f32) -> Stateful<Div> {
    let d = div().id(id).h(px(28.0)).px(px(pad_x)).rounded(px(r));
    d.flex().items_center().cursor_pointer()
}

fn click_opt(el: Stateful<Div>, cb: &Option<ClickCb>) -> Stateful<Div> {
    match cb.as_ref().map(Rc::clone) {
        Some(f) => el.on_click(move |e, w, cx| f(e, w, cx)),
        None => el,
    }
}

impl RenderOnce for SidebarView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Dark));
        let (c, ty) = (theme.tokens.colors, theme.tokens.typography);
        let (hover, border) = (to_gpui_hsla(c.hover), to_gpui_hsla(c.border));
        let (ink, secondary) = (to_gpui_hsla(c.ink), to_gpui_hsla(c.text.t2));
        let (muted, faint) = (to_gpui_hsla(c.ink_muted), to_gpui_hsla(c.text.t4));
        let (canvas, platform) = (to_gpui_hsla(c.canvas), PlatformInfo::current());

        let default_scroll = window
            .use_keyed_state("orbyn-sidebar-scroll", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let scroll_handle = self.scroll_handle.clone().unwrap_or(default_scroll);

        let kbd = div().px(px(4.0)).text_color(faint).text_size(px(ty.micro));
        let qj = row_shell("sidebar-quick-jump", 999.0, 10.0)
            .flex_1()
            .min_w_0();
        let qj = qj.h(px(30.0)).bg(canvas).border_1().border_color(border);
        let qj = qj.gap(px(7.0)).hover(move |s| s.bg(hover));
        let qj = qj.child(icon("icons/search.svg", 14.0, muted));
        let qj = qj.child(trunc_label("Quick jump", ty.meta, muted));
        let qj = click_opt(
            qj.child(kbd.child(platform.format_shortcut("K"))),
            &self.on_quick_jump,
        );

        let nt = row_shell("sidebar-new-thread", 8.0, 0.0).size(px(30.0));
        let nt = nt.flex_shrink_0().justify_center().bg(canvas).border_1();
        let nt = nt.border_color(border).hover(move |s| s.bg(hover));
        let new_thread = click_opt(
            nt.child(icon("icons/plus.svg", 14.0, ink)),
            &self.on_new_thread,
        );

        let top_bar = hrow(6.0).w_full().pb(px(4.0)).child(qj).child(new_thread);

        let mut nav_list = vstack(2.0);
        for item in SidebarNavItem::ALL {
            let active = item == self.state.active_nav;
            let id = SharedString::from(format!("sidebar-nav-{}", item.id()));
            let ic = icon(item.icon_path(), 14.0, if active { ink } else { muted });
            let mut row = row_shell(id, 8.0, 9.0).gap(px(8.0)).text_size(px(12.5));
            row = row.child(ic).child(item.label());
            row = if active {
                row.bg(to_gpui_hsla(c.active))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink)
            } else {
                row.text_color(secondary).hover(move |s| s.bg(hover))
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
            SegmentedControl::new("sidebar-thread-filter", opts, self.state.filter.id()).pill(true);
        if let Some(f) = self.on_filter_change.as_ref().map(Rc::clone) {
            filter_ctrl = filter_ctrl.on_select(move |id, w, cx| match id.as_ref() {
                "all" => f(ThreadFilter::All, w, cx),
                "active" => f(ThreadFilter::Active, w, cx),
                _ => {}
            });
        }

        let proj_lbl = div().px(px(5.0)).text_size(px(11.0)).text_color(muted);
        let projects_bar = hrow(6.0).w_full().pt(px(8.0)).pb(px(2.0)).px(px(4.0));
        let projects_bar = projects_bar.justify_between();
        let projects_bar = projects_bar
            .child(proj_lbl.font_weight(FontWeight::MEDIUM).child("Projects"))
            .child(filter_ctrl);

        let mut projects = vstack(6.0).id("sidebar-projects").w_full().flex_1();
        projects = projects
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll_handle);
        for group in &self.state.visible_projects() {
            let lbl = trunc_label(group.name.clone(), 12.0, ink).font_weight(FontWeight::MEDIUM);
            let hdr = hrow(6.0).h(px(26.0)).px(px(9.0));
            let hdr = hdr
                .child(icon("icons/chevron-down.svg", 12.0, muted))
                .child(lbl);
            let mut sec = vstack(1.0).child(hdr);
            for t in &group.threads {
                sec = sec.child(self.thread_row(t, &theme));
            }
            projects = projects.child(sec);
        }

        let settled = self.state.settled_threads();
        if !settled.is_empty() {
            let is_open = self.state.settled_open;
            let chev = if is_open {
                "icons/chevron-down.svg"
            } else {
                "icons/chevron-right.svg"
            };
            let badge = hrow(0.0).h(px(18.0)).px(px(6.0)).rounded(px(999.0));
            let badge = badge.bg(to_gpui_hsla(c.surfaces.raise)).justify_center();
            let badge = badge
                .text_size(px(10.5))
                .text_color(muted)
                .child(settled.len().to_string());
            let mut hdr = row_shell("sidebar-settled-drawer", 8.0, 9.0)
                .w_full()
                .gap(px(6.0));
            hdr = hdr
                .hover(move |s| s.bg(hover))
                .child(icon(chev, 12.0, muted));
            hdr = hdr.child(trunc_label("Settled", 12.0, muted).font_weight(FontWeight::MEDIUM));
            hdr = hdr.child(badge);
            if let Some(f) = self.on_toggle_settled.as_ref().map(Rc::clone) {
                hdr = hdr.on_click(move |_, w, cx| f(!is_open, w, cx));
            }
            let mut drawer = vstack(1.0).pt(px(4.0)).child(hdr);
            if is_open {
                for t in settled {
                    drawer = drawer.child(self.thread_row(t, &theme));
                }
            }
            projects = projects.child(drawer);
        }

        let sc = div()
            .text_size(px(10.5))
            .text_color(faint)
            .child(platform.format_shortcut(","));
        let st = row_shell("sidebar-settings", 8.0, 9.0)
            .w_full()
            .gap(px(8.0));
        let st = st
            .text_size(px(12.5))
            .text_color(secondary)
            .hover(move |s| s.bg(hover));
        let st = st.child(icon("icons/settings.svg", 14.0, muted));
        let settings = click_opt(
            st.child(div().flex_1().child("Settings")).child(sc),
            &self.on_open_settings,
        );

        let footer = div().pt(px(8.0)).border_t_1().border_color(border);
        let root = vstack(4.0)
            .id("orbyn-sidebar")
            .w(px(SIDEBAR_WIDTH_PX))
            .h_full();
        let root = root
            .flex_shrink_0()
            .p(px(10.0))
            .bg(sidebar_surface(theme.mode));
        root.border_r_1()
            .border_color(border)
            .child(top_bar)
            .child(nav_list)
            .child(projects_bar)
            .child(projects)
            .child(footer.child(settings))
    }
}
