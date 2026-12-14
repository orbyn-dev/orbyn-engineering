//! Skills & Memory secondary view: installed skills inspector and local
//! project memory viewer with live search, scope tags, and detail preview.

use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use super::{meta_badge, status_pill};

/// Scope ownership tag for installed skills and memory files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeTag {
    Global,
    Project,
}

impl ScopeTag {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Project => "Project",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

/// Metadata for an installed Orbyn skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEntry {
    pub id: String,
    pub name: String,
    pub scope: ScopeTag,
    pub source: String,
    pub enabled: bool,
    pub description: String,
}

/// Metadata and content preview for a local memory document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEntry {
    pub id: String,
    pub title: String,
    pub scope: ScopeTag,
    pub path: String,
    pub updated_ago: String,
    pub content: String,
}

/// Currently inspected item in the Skills & Memory detail pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillsMemorySelection {
    Skill(String),
    Memory(String),
}

/// Native GPUI Skills & Memory view.
pub struct SkillsMemoryView {
    skills: Vec<SkillEntry>,
    memories: Vec<MemoryEntry>,
    query: String,
    scope_filter: Option<ScopeTag>,
    selected: Option<SkillsMemorySelection>,
}

impl SkillsMemoryView {
    pub fn new(skills: Vec<SkillEntry>, memories: Vec<MemoryEntry>) -> Self {
        let selected = skills
            .first()
            .map(|s| SkillsMemorySelection::Skill(s.id.clone()))
            .or_else(|| {
                memories
                    .first()
                    .map(|m| SkillsMemorySelection::Memory(m.id.clone()))
            });
        Self {
            skills,
            memories,
            query: String::new(),
            scope_filter: None,
            selected,
        }
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_scope_filter(&mut self, scope: Option<ScopeTag>) {
        self.scope_filter = scope;
    }

    pub fn scope_filter(&self) -> Option<ScopeTag> {
        self.scope_filter
    }

    pub fn select(&mut self, selection: SkillsMemorySelection) {
        self.selected = Some(selection);
    }

    pub fn selected(&self) -> Option<&SkillsMemorySelection> {
        self.selected.as_ref()
    }

    /// Resolves the active selection against the currently visible (filtered)
    /// skills and memories, falling back to the first visible skill, then the
    /// first visible memory, or `None` when both lists are empty.
    pub fn resolved_selection(&self) -> Option<SkillsMemorySelection> {
        let visible_skills = self.filtered_skills();
        let visible_memories = self.filtered_memories();
        if let Some(sel) = &self.selected {
            let is_visible = match sel {
                SkillsMemorySelection::Skill(id) => visible_skills.iter().any(|s| s.id == *id),
                SkillsMemorySelection::Memory(id) => visible_memories.iter().any(|m| m.id == *id),
            };
            if is_visible {
                return Some(sel.clone());
            }
        }
        visible_skills
            .first()
            .map(|s| SkillsMemorySelection::Skill(s.id.clone()))
            .or_else(|| {
                visible_memories
                    .first()
                    .map(|m| SkillsMemorySelection::Memory(m.id.clone()))
            })
    }

    /// Toggles enabled/disabled state for a skill by ID, returning the new value.
    pub fn toggle_skill(&mut self, id: &str) -> Option<bool> {
        let skill = self.skills.iter_mut().find(|s| s.id == id)?;
        skill.enabled = !skill.enabled;
        Some(skill.enabled)
    }

    /// Returns installed skills matching the active scope filter and search query.
    pub fn filtered_skills(&self) -> Vec<&SkillEntry> {
        let needle = self.query.trim().to_ascii_lowercase();
        self.skills
            .iter()
            .filter(|skill| self.scope_filter.is_none_or(|scope| skill.scope == scope))
            .filter(|skill| {
                if needle.is_empty() {
                    return true;
                }
                skill.name.to_ascii_lowercase().contains(&needle)
                    || skill.description.to_ascii_lowercase().contains(&needle)
                    || skill.source.to_ascii_lowercase().contains(&needle)
                    || skill.scope.label().to_ascii_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Returns memory entries matching the active scope filter and search query.
    pub fn filtered_memories(&self) -> Vec<&MemoryEntry> {
        let needle = self.query.trim().to_ascii_lowercase();
        self.memories
            .iter()
            .filter(|mem| self.scope_filter.is_none_or(|scope| mem.scope == scope))
            .filter(|mem| {
                if needle.is_empty() {
                    return true;
                }
                mem.title.to_ascii_lowercase().contains(&needle)
                    || mem.content.to_ascii_lowercase().contains(&needle)
                    || mem.path.to_ascii_lowercase().contains(&needle)
                    || mem.scope.label().to_ascii_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Representative sample data matching `#ng-secondary-mobile`.
    pub fn sample() -> Self {
        Self::new(
            vec![
                SkillEntry {
                    id: "skill-ui-design".into(),
                    name: "orbyn-ui-design".into(),
                    scope: ScopeTag::Global,
                    source: "orbyn-engineering/.agents/skills".into(),
                    enabled: true,
                    description: "Design, implement, and review calm native & web product UI."
                        .into(),
                },
                SkillEntry {
                    id: "skill-rust-gpui".into(),
                    name: "rust-gpui".into(),
                    scope: ScopeTag::Project,
                    source: "desktop/orbyn-native/.skills".into(),
                    enabled: true,
                    description: "GPUI 0.3 layout, theme token mapping, and 120fps motion rules."
                        .into(),
                },
                SkillEntry {
                    id: "skill-tdd".into(),
                    name: "tdd".into(),
                    scope: ScopeTag::Global,
                    source: "orbyn-engineering/.agents/skills".into(),
                    enabled: false,
                    description: "Black-box edge testing and regression verification discipline."
                        .into(),
                },
            ],
            vec![
                MemoryEntry {
                    id: "mem-tokens".into(),
                    title: "Unified Native Design Tokens".into(),
                    scope: ScopeTag::Project,
                    path: "desktop/orbyn-native/tokens/native-tokens.json".into(),
                    updated_ago: "12m ago".into(),
                    content: "tokens/native-tokens.json drives GPUI, Web/PWA, iOS SwiftUI, and Android Compose palettes and motion springs.".into(),
                },
                MemoryEntry {
                    id: "mem-prefs".into(),
                    title: "Workspace Preferences".into(),
                    scope: ScopeTag::Global,
                    path: "~/.orbyn/memory/preferences.md".into(),
                    updated_ago: "2d ago".into(),
                    content: "Prefer isolated worktrees and supervised approval mode for shell commands.".into(),
                },
            ],
        )
    }

    fn render_detail(&self, theme: &OrbynThemeContext) -> impl IntoElement {
        let c = theme.tokens.colors;
        let s = c.semantic;

        match self.resolved_selection().as_ref() {
            Some(SkillsMemorySelection::Skill(id)) => {
                if let Some(skill) = self.skills.iter().find(|item| item.id == *id) {
                    let (fg, bg, bd, state_label) = if skill.enabled {
                        (s.green, s.green_bg, s.green_border, "Enabled")
                    } else {
                        (c.text.t3, c.surfaces.raise, c.borders.line2, "Disabled")
                    };
                    return div()
                        .flex_1()
                        .p(px(16.0))
                        .rounded(px(theme.tokens.radii.lg))
                        .bg(to_gpui_hsla(c.surfaces.main))
                        .border_1()
                        .border_color(to_gpui_hsla(c.borders.line))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(theme.tokens.typography.title))
                                        .text_color(to_gpui_hsla(c.text.t1))
                                        .child(skill.name.clone()),
                                )
                                .child(status_pill(state_label, fg, bg, bd, theme)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(meta_badge(skill.scope.label(), theme))
                                .child(meta_badge(&skill.source, theme)),
                        )
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.body))
                                .text_color(to_gpui_hsla(c.text.t2))
                                .child(skill.description.clone()),
                        );
                }
            }
            Some(SkillsMemorySelection::Memory(id)) => {
                if let Some(mem) = self.memories.iter().find(|item| item.id == *id) {
                    return div()
                        .flex_1()
                        .p(px(16.0))
                        .rounded(px(theme.tokens.radii.lg))
                        .bg(to_gpui_hsla(c.surfaces.main))
                        .border_1()
                        .border_color(to_gpui_hsla(c.borders.line))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.title))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(mem.title.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(meta_badge(mem.scope.label(), theme))
                                .child(meta_badge(&mem.path, theme))
                                .child(meta_badge(&mem.updated_ago, theme)),
                        )
                        .child(
                            div()
                                .p(px(10.0))
                                .rounded(px(theme.tokens.radii.md))
                                .bg(to_gpui_hsla(c.surfaces.bg))
                                .border_1()
                                .border_color(to_gpui_hsla(c.borders.line))
                                .text_size(px(theme.tokens.typography.body))
                                .text_color(to_gpui_hsla(c.text.t2))
                                .child(mem.content.clone()),
                        );
                }
            }
            None => {}
        }

        div()
            .flex_1()
            .p(px(16.0))
            .rounded(px(theme.tokens.radii.lg))
            .bg(to_gpui_hsla(c.surfaces.main))
            .border_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .text_size(px(theme.tokens.typography.body))
            .text_color(to_gpui_hsla(c.text.t3))
            .child("Select a skill or memory entry to inspect its details.")
    }
}

impl Render for SkillsMemoryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let s = c.semantic;

        let scope_options: [(Option<ScopeTag>, &str, &str); 3] = [
            (None, "All scopes", "all"),
            (Some(ScopeTag::Global), "Global", "global"),
            (Some(ScopeTag::Project), "Project", "project"),
        ];
        let mut scope_bar = div().flex().items_center().gap(px(6.0));
        for (scope, label, id_suffix) in scope_options {
            let active = self.scope_filter == scope;
            scope_bar = scope_bar.child(
                div()
                    .id(SharedString::from(format!("skills-scope-{id_suffix}")))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(theme.tokens.radii.sm))
                    .bg(to_gpui_hsla(if active {
                        c.surfaces.sel
                    } else {
                        c.surfaces.raise
                    }))
                    .border_1()
                    .border_color(to_gpui_hsla(if active {
                        c.borders.line2
                    } else {
                        c.borders.line
                    }))
                    .text_size(px(theme.tokens.typography.meta))
                    .text_color(to_gpui_hsla(if active { c.text.t1 } else { c.text.t3 }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.set_scope_filter(scope);
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let skills: Vec<SkillEntry> = self.filtered_skills().into_iter().cloned().collect();
        let memories: Vec<MemoryEntry> = self.filtered_memories().into_iter().cloned().collect();
        let active_selection = self.resolved_selection();

        let mut left_col = div().w(px(360.0)).flex().flex_col().gap(px(10.0)).child(
            div()
                .text_size(px(theme.tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t3))
                .child(format!("Installed Skills ({})", skills.len())),
        );

        for skill in skills {
            let is_sel =
                active_selection.as_ref() == Some(&SkillsMemorySelection::Skill(skill.id.clone()));
            let (fg, bg, bd, label) = if skill.enabled {
                (s.green, s.green_bg, s.green_border, "Enabled")
            } else {
                (c.text.t3, c.surfaces.raise, c.borders.line2, "Disabled")
            };
            let skill_id = skill.id.clone();
            left_col = left_col.child(
                div()
                    .id(SharedString::from(format!("skill-row-{}", skill.id)))
                    .p(px(10.0))
                    .rounded(px(theme.tokens.radii.md))
                    .bg(to_gpui_hsla(if is_sel {
                        c.surfaces.sel
                    } else {
                        c.surfaces.main
                    }))
                    .border_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.select(SkillsMemorySelection::Skill(skill_id.clone()));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(theme.tokens.typography.body))
                                    .text_color(to_gpui_hsla(c.text.t1))
                                    .child(skill.name),
                            )
                            .child(meta_badge(skill.scope.label(), &theme)),
                    )
                    .child(status_pill(label, fg, bg, bd, &theme)),
            );
        }

        left_col = left_col.child(
            div()
                .pt(px(6.0))
                .text_size(px(theme.tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t3))
                .child(format!("Local Memory ({})", memories.len())),
        );

        for mem in memories {
            let is_sel =
                active_selection.as_ref() == Some(&SkillsMemorySelection::Memory(mem.id.clone()));
            let mem_id = mem.id.clone();
            left_col = left_col.child(
                div()
                    .id(SharedString::from(format!("memory-row-{}", mem.id)))
                    .p(px(10.0))
                    .rounded(px(theme.tokens.radii.md))
                    .bg(to_gpui_hsla(if is_sel {
                        c.surfaces.sel
                    } else {
                        c.surfaces.main
                    }))
                    .border_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.select(SkillsMemorySelection::Memory(mem_id.clone()));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.body))
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child(mem.title),
                    )
                    .child(meta_badge(mem.scope.label(), &theme)),
            );
        }

        div()
            .size_full()
            .p(px(16.0))
            .bg(to_gpui_hsla(c.surfaces.bg))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(theme.tokens.typography.heading))
                    .text_color(to_gpui_hsla(c.text.t1))
                    .child("Skills & Project Memory"),
            )
            .child(scope_bar)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .gap(px(12.0))
                    .child(left_col)
                    .child(self.render_detail(&theme)),
            )
    }
}
