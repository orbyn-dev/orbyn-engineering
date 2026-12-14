//! Skills & Memory secondary view: calm 2-column inspector with real `TextInput` search,
//! scope `SegmentedControl`, `ToggleSwitch` skill toggles, SVG icons, and hairline detail pane.

use gpui::{
    AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{
    OrbynThemeContext, SegmentOption, SegmentedControl, StatusPill, StatusTone, TextInput,
    TextInputEvent, TextInputState, ToggleSwitch, to_gpui_hsla,
};

pub use super::skills_memory_model::{MemoryEntry, ScopeTag, SkillEntry, SkillsMemorySelection};
use super::skills_memory_model::{sample_memories, sample_skills};
use super::{meta_badge, svg_icon, text_line};

/// Native GPUI Skills & Memory view.
pub struct SkillsMemoryView {
    skills: Vec<SkillEntry>,
    memories: Vec<MemoryEntry>,
    query: String,
    query_dirty: bool,
    search_input: Option<Entity<TextInputState>>,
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
            query_dirty: false,
            search_input: None,
            scope_filter: None,
            selected,
        }
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.query_dirty = true;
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
        Self::new(sample_skills(), sample_memories())
    }

    fn ensure_search_input(&mut self, cx: &mut Context<Self>) -> Entity<TextInputState> {
        if let Some(input) = &self.search_input {
            if self.query_dirty {
                let q = self.query.clone();
                self.query_dirty = false;
                input.update(cx, |state, cx| {
                    if state.text() != q {
                        state.set_text(q, cx);
                    }
                });
            }
            return input.clone();
        }
        let initial = self.query.clone();
        self.query_dirty = false;
        let input = cx
            .new(|cx| TextInputState::single_line(cx, "Search skills & memory...").value(initial));
        cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| {
            let (TextInputEvent::Change(q) | TextInputEvent::Submit(q)) = event;
            if this.query != *q {
                this.query = q.clone();
                this.query_dirty = false;
                cx.notify();
            }
        })
        .detach();
        self.search_input = Some(input.clone());
        input
    }

    fn render_detail(
        &self,
        theme: &OrbynThemeContext,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = theme.tokens.colors;

        match self.resolved_selection().as_ref() {
            Some(SkillsMemorySelection::Skill(id)) => {
                if let Some(skill) = self.skills.iter().find(|item| item.id == *id) {
                    let skill_id = skill.id.clone();
                    let entity = cx.entity().clone();
                    let pill = StatusPill::new(if skill.enabled {
                        StatusTone::Done
                    } else {
                        StatusTone::Idle
                    })
                    .label(if skill.enabled { "Enabled" } else { "Disabled" });

                    return div()
                        .id("skills-detail-scroll")
                        .flex_1()
                        .h_full()
                        .overflow_y_scroll()
                        .px(px(28.0))
                        .py(px(24.0))
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
                        .child(
                            div()
                                .pb(px(14.0))
                                .border_b_1()
                                .border_color(to_gpui_hsla(c.borders.line))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .child(svg_icon("sparkles", 16.0, c.semantic.accent))
                                        .child(
                                            div()
                                                .text_size(px(17.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(to_gpui_hsla(c.text.t1))
                                                .child(skill.name.clone()),
                                        ),
                                )
                                .child(
                                    div().flex().items_center().gap(px(10.0)).child(pill).child(
                                        ToggleSwitch::new(
                                            SharedString::from(format!(
                                                "skill-detail-toggle-{}",
                                                skill.id
                                            )),
                                            skill.enabled,
                                        )
                                        .on_change(
                                            move |_, _ev, _w, cx| {
                                                entity.update(cx, |view, cx| {
                                                    view.toggle_skill(&skill_id);
                                                    cx.notify();
                                                });
                                            },
                                        ),
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(meta_badge(skill.scope.label(), theme))
                                .child(text_line(skill.source.clone(), 12.0, c.text.t3)),
                        )
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(skill.description.clone()),
                        );
                }
            }
            Some(SkillsMemorySelection::Memory(id)) => {
                if let Some(mem) = self.memories.iter().find(|item| item.id == *id) {
                    return div()
                        .id("skills-detail-scroll")
                        .flex_1()
                        .h_full()
                        .overflow_y_scroll()
                        .px(px(28.0))
                        .py(px(24.0))
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
                        .child(
                            div()
                                .pb(px(14.0))
                                .border_b_1()
                                .border_color(to_gpui_hsla(c.borders.line))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .child(svg_icon("book-open", 16.0, c.text.t2))
                                        .child(
                                            div()
                                                .text_size(px(17.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(to_gpui_hsla(c.text.t1))
                                                .child(mem.title.clone()),
                                        ),
                                )
                                .child(meta_badge(mem.scope.label(), theme)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(text_line(mem.path.clone(), 12.0, c.text.t3))
                                .child(text_line(
                                    format!("Updated {}", mem.updated_ago),
                                    12.0,
                                    c.text.t4,
                                )),
                        )
                        .child(
                            div()
                                .p(px(14.0))
                                .rounded(px(10.0))
                                .bg(to_gpui_hsla(c.surfaces.bg))
                                .text_size(px(13.5))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(mem.content.clone()),
                        );
                }
            }
            None => {}
        }

        div()
            .id("skills-detail-empty")
            .flex_1()
            .h_full()
            .px(px(28.0))
            .py(px(24.0))
            .child(text_line(
                "Select a skill or memory entry to inspect its details.",
                13.0,
                c.text.t3,
            ))
    }
}

impl Render for SkillsMemoryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let hover_bg = to_gpui_hsla(c.surfaces.hover);
        let search_state = self.ensure_search_input(cx);

        let selected_scope_id = match self.scope_filter {
            None => "all",
            Some(ScopeTag::Global) => "global",
            Some(ScopeTag::Project) => "project",
        };
        let entity_scope = cx.entity().clone();
        let scope_seg = SegmentedControl::new(
            "skills-scope-seg",
            vec![
                SegmentOption::new("all", "All"),
                SegmentOption::new("global", "Global"),
                SegmentOption::new("project", "Project"),
            ],
            selected_scope_id,
        )
        .pill(true)
        .on_select(move |id, _window, cx| {
            let scope = match id.as_ref() {
                "global" => Some(ScopeTag::Global),
                "project" => Some(ScopeTag::Project),
                _ => None,
            };
            entity_scope.update(cx, |view, cx| {
                view.set_scope_filter(scope);
                cx.notify();
            });
        });

        let search_bar = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(svg_icon("search", 14.0, c.text.t3))
            .child(
                div()
                    .flex_1()
                    .child(TextInput::new("skills-search-input", &search_state).min_height(30.0)),
            );

        let skills: Vec<SkillEntry> = self.filtered_skills().into_iter().cloned().collect();
        let memories: Vec<MemoryEntry> = self.filtered_memories().into_iter().cloned().collect();
        let active_selection = self.resolved_selection();

        let mut list = div()
            .id("skills-list-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(14.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.text.t3))
                    .child(format!("Installed Skills ({})", skills.len())),
            );

        for skill in skills {
            let is_sel =
                active_selection.as_ref() == Some(&SkillsMemorySelection::Skill(skill.id.clone()));
            let skill_id_click = skill.id.clone();
            let skill_id_toggle = skill.id.clone();
            let entity_toggle = cx.entity().clone();

            list = list.child(
                div()
                    .id(SharedString::from(format!("skill-row-{}", skill.id)))
                    .px(px(14.0))
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .bg(to_gpui_hsla(if is_sel {
                        c.surfaces.sel
                    } else {
                        RgbaColor::from_hex_alpha(0x00_00_00, 0.0)
                    }))
                    .hover(move |s| s.bg(hover_bg))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.select(SkillsMemorySelection::Skill(skill_id_click.clone()));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .child(svg_icon(
                                "sparkles",
                                14.0,
                                if skill.enabled {
                                    c.semantic.accent
                                } else {
                                    c.text.t4
                                },
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(to_gpui_hsla(c.text.t1))
                                            .child(skill.name),
                                    )
                                    .child(text_line(skill.scope.label(), 11.0, c.text.t3)),
                            ),
                    )
                    .child(
                        ToggleSwitch::new(
                            SharedString::from(format!("skill-toggle-{}", skill.id)),
                            skill.enabled,
                        )
                        .on_change(move |_, _ev, _w, cx| {
                            entity_toggle.update(cx, |view, cx| {
                                view.toggle_skill(&skill_id_toggle);
                                cx.notify();
                            });
                        }),
                    ),
            );
        }

        list = list.child(
            div()
                .px(px(14.0))
                .pt(px(14.0))
                .pb(px(8.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_gpui_hsla(c.text.t3))
                .child(format!("Local Memory ({})", memories.len())),
        );

        for mem in memories {
            let is_sel =
                active_selection.as_ref() == Some(&SkillsMemorySelection::Memory(mem.id.clone()));
            let mem_id = mem.id.clone();

            list = list.child(
                div()
                    .id(SharedString::from(format!("memory-row-{}", mem.id)))
                    .px(px(14.0))
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .bg(to_gpui_hsla(if is_sel {
                        c.surfaces.sel
                    } else {
                        RgbaColor::from_hex_alpha(0x00_00_00, 0.0)
                    }))
                    .hover(move |s| s.bg(hover_bg))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.select(SkillsMemorySelection::Memory(mem_id.clone()));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .child(svg_icon("book-open", 14.0, c.text.t3))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(to_gpui_hsla(c.text.t1))
                                            .child(mem.title),
                                    )
                                    .child(text_line(mem.updated_ago, 11.0, c.text.t3)),
                            ),
                    )
                    .child(meta_badge(mem.scope.label(), &theme)),
            );
        }

        let left_col = div()
            .w(px(330.0))
            .h_full()
            .flex_shrink_0()
            .bg(to_gpui_hsla(c.surfaces.bg))
            .border_r_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(14.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child("Skills & Memory"),
                    )
                    .child(scope_seg)
                    .child(search_bar),
            )
            .child(list);

        div()
            .size_full()
            .bg(to_gpui_hsla(c.surfaces.main))
            .flex()
            .child(left_col)
            .child(self.render_detail(&theme, cx))
    }
}
