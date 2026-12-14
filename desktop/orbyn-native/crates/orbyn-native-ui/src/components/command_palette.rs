//! Native GPUI Command Palette (`⌘K` / `Ctrl+K`) with deterministic fuzzy ranking.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::RgbaColor;

use crate::components::read_theme_or_default;
use crate::theme_context::to_gpui_hsla;

/// Single searchable entry inside [`CommandPalette`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandItem {
    pub id: SharedString,
    pub title: SharedString,
    pub subtitle: Option<SharedString>,
    pub shortcut: Option<SharedString>,
    pub category: SharedString,
}

impl CommandItem {
    /// Creates a new [`CommandItem`].
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        category: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            shortcut: None,
            category: category.into(),
        }
    }

    /// Attaches an optional subtitle/description line.
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Attaches an optional keyboard shortcut label (e.g. `"⌘K"` or `"Ctrl+Shift+P"`).
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }
}

fn score_token_against(haystack_lower: &str, token_lower: &str) -> Option<i32> {
    if token_lower.is_empty() {
        return Some(0);
    }
    if haystack_lower == token_lower {
        return Some(120);
    }
    if haystack_lower.starts_with(token_lower) {
        return Some(95);
    }
    if let Some(pos) = haystack_lower.find(token_lower) {
        let boundary_bonus = if pos == 0
            || haystack_lower
                .as_bytes()
                .get(pos.saturating_sub(1))
                .is_some_and(|b| !b.is_ascii_alphanumeric())
        {
            20
        } else {
            0
        };
        return Some(65 + boundary_bonus - (pos.min(30) as i32));
    }

    let mut chars = token_lower.chars().peekable();
    let mut consecutive = 0i32;
    let mut score = 0i32;
    let mut prev_matched = false;
    for ch in haystack_lower.chars() {
        if chars.peek() == Some(&ch) {
            chars.next();
            if prev_matched {
                consecutive += 1;
                score += 6 + consecutive * 2;
            } else {
                consecutive = 0;
                score += 4;
            }
            prev_matched = true;
            if chars.peek().is_none() {
                return Some(score);
            }
        } else {
            prev_matched = false;
        }
    }
    None
}

fn score_item(item: &CommandItem, tokens: &[String]) -> Option<i32> {
    let title = item.title.to_lowercase();
    let category = item.category.to_lowercase();
    let subtitle = item
        .subtitle
        .as_deref()
        .map(str::to_lowercase)
        .unwrap_or_default();

    let mut total = 0i32;
    for tok in tokens {
        let mut best: Option<i32> = None;
        if let Some(s) = score_token_against(&title, tok) {
            best = Some(best.map_or(s * 3, |cur| cur.max(s * 3)));
        }
        if let Some(s) = score_token_against(&category, tok) {
            best = Some(best.map_or(s * 2, |cur| cur.max(s * 2)));
        }
        if !subtitle.is_empty()
            && let Some(s) = score_token_against(&subtitle, tok)
        {
            best = Some(best.map_or(s, |cur| cur.max(s)));
        }
        total += best?;
    }
    Some(total)
}

/// Pure case-insensitive multi-token fuzzy filter returning indices into `items`,
/// ranked highest-score first with deterministic tie-breaking by original index.
pub fn fuzzy_filter_commands(items: &[CommandItem], query: &str) -> Vec<usize> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|t| !t.is_empty())
        .collect();

    if tokens.is_empty() {
        return (0..items.len()).collect();
    }

    let mut scored: Vec<(i32, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| score_item(item, &tokens).map(|score| (score, idx)))
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, idx)| idx).collect()
}

type SelectHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App) + 'static>;
type DismissHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Modal command palette overlay (`⌘K` / `Ctrl+K`) with search display, ranked results,
/// active highlight, and keyboard shortcut keycaps.
#[derive(IntoElement)]
pub struct CommandPalette {
    id: ElementId,
    query: SharedString,
    placeholder: SharedString,
    items: Vec<CommandItem>,
    selected_index: usize,
    on_select: Option<SelectHandler>,
    on_dismiss: Option<DismissHandler>,
}

impl CommandPalette {
    /// Creates a new [`CommandPalette`] with the current `query` and full `items` list.
    pub fn new(query: impl Into<SharedString>, items: Vec<CommandItem>) -> Self {
        Self {
            id: ElementId::Name("cmd-palette".into()),
            query: query.into(),
            placeholder: SharedString::from("Type a command or search…"),
            items,
            selected_index: 0,
            on_select: None,
            on_dismiss: None,
        }
    }

    /// Sets a custom element ID to scope all child interactive IDs.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    /// Sets the search input placeholder when `query` is empty.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Sets the currently highlighted result index within the filtered list.
    pub fn selected_index(mut self, index: usize) -> Self {
        self.selected_index = index;
        self
    }

    /// Registers a callback invoked with the chosen command's `id`.
    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Registers a callback invoked when the backdrop or close button is clicked.
    pub fn on_dismiss(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for CommandPalette {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let hover_bg = to_gpui_hsla(c.hover);

        let filtered = fuzzy_filter_commands(&self.items, self.query.as_ref());
        let clamped_selected = if filtered.is_empty() {
            0
        } else {
            self.selected_index.min(filtered.len() - 1)
        };

        let query_empty = self.query.is_empty();
        let query_text = if query_empty {
            self.placeholder
        } else {
            self.query
        };

        let mut list = div()
            .id("cmd-palette-list")
            .w_full()
            .max_h(px(320.0))
            .overflow_y_scroll()
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0));

        if filtered.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .py(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(theme.tokens.typography.meta))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child("No matching commands"),
            );
        } else {
            for (rank, item_idx) in filtered.into_iter().enumerate() {
                let item = &self.items[item_idx];
                let is_selected = rank == clamped_selected;
                let cmd_id = item.id.clone();
                let row_id = SharedString::from(format!("cmd-item-{rank}-{}", item.id));

                let mut text_col = div().flex().flex_col().gap(px(1.0)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.body))
                                .font_weight(if is_selected {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(to_gpui_hsla(c.ink))
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.micro))
                                .text_color(to_gpui_hsla(c.ink_muted))
                                .child(item.category.clone()),
                        ),
                );

                if let Some(subtitle) = &item.subtitle {
                    text_col = text_col.child(
                        div()
                            .text_size(px(theme.tokens.typography.caption))
                            .text_color(to_gpui_hsla(c.ink_muted))
                            .child(subtitle.clone()),
                    );
                }

                let mut row = div()
                    .id(row_id)
                    .w_full()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(theme.tokens.radii.sm))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover_bg))
                    .child(text_col);

                if is_selected {
                    row = row.bg(to_gpui_hsla(c.active));
                }

                if let Some(shortcut) = &item.shortcut {
                    row = row.child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(theme.tokens.radii.xs))
                            .bg(to_gpui_hsla(c.surface))
                            .border_1()
                            .border_color(to_gpui_hsla(c.border_strong))
                            .text_size(px(theme.tokens.typography.micro))
                            .text_color(to_gpui_hsla(c.ink_muted))
                            .child(shortcut.clone()),
                    );
                }

                if let Some(on_select) = self.on_select.as_ref().map(Rc::clone) {
                    row = row.on_click(move |_event, window, cx| {
                        cx.stop_propagation();
                        on_select(&cmd_id, window, cx);
                    });
                }

                list = list.child(row);
            }
        }

        let mut esc_cap = div()
            .id("cmd-palette-esc")
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(theme.tokens.radii.xs))
            .bg(to_gpui_hsla(c.surface))
            .border_1()
            .border_color(to_gpui_hsla(c.border_strong))
            .text_size(px(theme.tokens.typography.micro))
            .text_color(to_gpui_hsla(c.ink_muted))
            .cursor_pointer()
            .child("ESC");

        if let Some(on_dismiss) = self.on_dismiss.as_ref().map(Rc::clone) {
            esc_cap = esc_cap.on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_dismiss(event, window, cx);
            });
        }

        let dialog = div()
            .id("cmd-palette-dialog")
            .occlude()
            .on_click(|_event, _window, cx| cx.stop_propagation())
            .w(px(540.0))
            .rounded(px(theme.tokens.radii.lg))
            .bg(to_gpui_hsla(c.elevated))
            .border_1()
            .border_color(to_gpui_hsla(c.border_strong))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .h(px(44.0))
                    .px(px(14.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(theme.tokens.typography.body))
                            .text_color(to_gpui_hsla(if query_empty { c.ink_muted } else { c.ink }))
                            .child(query_text),
                    )
                    .child(esc_cap),
            )
            .child(list);

        let mut backdrop = div()
            .id(self.id)
            .occlude()
            .absolute()
            .inset_0()
            .bg(to_gpui_hsla(RgbaColor::from_hex_alpha(0x00_00_00, 0.45)))
            .pt(px(72.0))
            .flex()
            .justify_center()
            .items_start()
            .child(dialog);

        if let Some(on_dismiss) = self.on_dismiss {
            backdrop = backdrop.on_click(move |event, window, cx| on_dismiss(event, window, cx));
        }

        backdrop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_commands() -> Vec<CommandItem> {
        vec![
            CommandItem::new("new-session", "New Session", "Workspace")
                .subtitle("Start a fresh coding session")
                .shortcut("⌘N"),
            CommandItem::new("toggle-theme", "Toggle Theme", "Appearance")
                .subtitle("Cycle Light, Dark, and Dim")
                .shortcut("⌘⇧T"),
            CommandItem::new("open-settings", "Open Settings", "Preferences")
                .subtitle("Configure providers and keybindings")
                .shortcut("⌘,"),
            CommandItem::new("switch-model", "Switch Model", "Agent")
                .subtitle("Choose Claude, Codex, or Gemini"),
        ]
    }

    #[test]
    fn empty_query_returns_all_in_original_order() {
        let items = sample_commands();
        assert_eq!(fuzzy_filter_commands(&items, ""), vec![0, 1, 2, 3]);
        assert_eq!(fuzzy_filter_commands(&items, "   "), vec![0, 1, 2, 3]);
    }

    #[test]
    fn multi_token_case_insensitive_ranking_and_tie_breaking() {
        let items = sample_commands();
        assert_eq!(fuzzy_filter_commands(&items, "toggle"), vec![1]);
        assert_eq!(fuzzy_filter_commands(&items, "model gemini"), vec![3]);
        let res = fuzzy_filter_commands(&items, "ns");
        assert!(res.contains(&0));
        assert!(fuzzy_filter_commands(&items, "zzzzzz").is_empty());

        let tied = vec![
            CommandItem::new("a", "Run Task", "Tools"),
            CommandItem::new("b", "Run Task", "Tools"),
        ];
        assert_eq!(fuzzy_filter_commands(&tied, "run"), vec![0, 1]);
    }
}
