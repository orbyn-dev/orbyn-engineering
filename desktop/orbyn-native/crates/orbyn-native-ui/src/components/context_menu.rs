//! Native GPUI elevated context menu popover with sections, icons, shortcuts, and destructive ink.

use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, deferred, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeMode};

use crate::components::read_theme_or_default;
use crate::theme_context::{semantic_tints, to_gpui_hsla};

type SelectHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App) + 'static>;
type CloseHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

const DEFAULT_MENU_WIDTH_PX: f32 = 220.0;

/// Single actionable row inside a [`ContextMenuSection`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<SharedString>,
    pub shortcut: Option<SharedString>,
    pub destructive: bool,
    pub disabled: bool,
}

impl ContextMenuItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            destructive: false,
            disabled: false,
        }
    }
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }
    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Logical group of [`ContextMenuItem`] rows separated by hairline dividers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuSection {
    pub items: Vec<ContextMenuItem>,
}

impl ContextMenuSection {
    pub fn new(items: Vec<ContextMenuItem>) -> Self {
        Self { items }
    }
}

/// Reusable elevated GPUI context menu popover wrapped in `deferred(...).with_priority(1)`.
#[derive(IntoElement)]
pub struct ContextMenu {
    id: ElementId,
    sections: Vec<ContextMenuSection>,
    width_px: f32,
    on_select: Option<SelectHandler>,
    on_close: Option<CloseHandler>,
}

impl ContextMenu {
    pub fn new(id: impl Into<ElementId>, sections: Vec<ContextMenuSection>) -> Self {
        Self {
            id: id.into(),
            sections,
            width_px: DEFAULT_MENU_WIDTH_PX,
            on_select: None,
            on_close: None,
        }
    }

    pub fn width(mut self, width_px: f32) -> Self {
        if width_px.is_finite() && width_px > 0.0 {
            self.width_px = width_px;
        }
        self
    }

    pub fn on_select(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    pub fn on_close(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(f));
        self
    }
}

fn popover_tokens(mode: ThemeMode) -> (Hsla, Hsla) {
    let surface = match mode {
        ThemeMode::Light => RgbaColor::from_hex_alpha(0xff_ff_ff, 0.98),
        ThemeMode::Dark => RgbaColor::from_hex_alpha(0x18_18_1b, 0.98),
        ThemeMode::Dim => RgbaColor::from_hex_alpha(0x20_20_24, 0.98),
    };
    let hairline = match mode {
        ThemeMode::Light => RgbaColor::from_hex_alpha(0x00_00_00, 0.08),
        ThemeMode::Dark | ThemeMode::Dim => RgbaColor::from_hex_alpha(0xff_ff_ff, 0.10),
    };
    (to_gpui_hsla(surface), to_gpui_hsla(hairline))
}

fn item_id(root_id: &ElementId, sec: usize, idx: usize, key: &str) -> ElementId {
    ElementId::Name(SharedString::from(format!("{root_id}-s{sec}-i{idx}-{key}")))
}

impl RenderOnce for ContextMenu {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let tints = semantic_tints(theme.mode);
        let (surface, hairline) = popover_tokens(theme.mode);
        let hover_bg = to_gpui_hsla(c.hover);
        let root_id = self.id;

        let mut menu = div()
            .id(root_id.clone())
            .occlude()
            .w(px(self.width_px))
            .p(px(5.0))
            .rounded(px(14.0))
            .bg(surface)
            .border_1()
            .border_color(hairline)
            .shadow_md()
            .flex()
            .flex_col()
            .gap(px(2.0));

        if let Some(on_close) = self.on_close.as_ref().map(Rc::clone) {
            menu = menu.on_mouse_down_out(move |_e, w, cx| on_close(w, cx));
        }

        let mut rendered = 0usize;
        for (sec_idx, section) in self.sections.into_iter().enumerate() {
            if section.items.is_empty() {
                continue;
            }
            if rendered > 0 {
                menu = menu.child(div().h(px(1.0)).mx(px(6.0)).my(px(4.0)).bg(hairline));
            }
            rendered += 1;

            for (idx, item) in section.items.into_iter().enumerate() {
                let row_id = item_id(&root_id, sec_idx, idx, item.id.as_ref());
                let (ink, row_hover) = if item.destructive {
                    (tints.red, tints.red_bg)
                } else {
                    (to_gpui_hsla(c.ink), hover_bg)
                };

                let mut left = div().flex().items_center().gap(px(8.0)).min_w_0();
                if let Some(ic) = item.icon {
                    let icon_el = div().w(px(15.0)).text_size(px(12.0)).text_color(ink);
                    left = left.child(icon_el.child(ic));
                }
                let lbl = div()
                    .truncate()
                    .text_size(px(theme.tokens.typography.meta))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink);
                left = left.child(lbl.child(item.label));

                let mut row = div()
                    .id(row_id)
                    .px(px(9.0))
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(left);

                if let Some(sc) = item.shortcut {
                    let muted = to_gpui_hsla(c.ink_muted);
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .text_color(muted)
                            .child(sc),
                    );
                }

                if item.disabled {
                    row = row.opacity(0.45).cursor_default();
                } else {
                    row = row.cursor_pointer().hover(move |s| s.bg(row_hover));
                    if self.on_select.is_some() || self.on_close.is_some() {
                        let on_select = self.on_select.as_ref().map(Rc::clone);
                        let on_close = self.on_close.as_ref().map(Rc::clone);
                        let key = item.id;
                        row = row.on_click(move |_e, w, cx| {
                            cx.stop_propagation();
                            if let Some(ref f) = on_select {
                                f(&key, w, cx);
                            }
                            if let Some(ref f) = on_close {
                                f(w, cx);
                            }
                        });
                    }
                }
                menu = menu.child(row);
            }
        }
        deferred(menu).with_priority(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_scoped_ids_and_tokens() {
        let rename = ContextMenuItem::new("rename", "Rename")
            .icon("✎")
            .shortcut("R");
        let delete = ContextMenuItem::new("delete", "Delete")
            .destructive(true)
            .disabled(true);
        assert!(!rename.destructive && rename.shortcut.as_deref() == Some("R"));
        assert!(delete.destructive && delete.disabled);

        let m = ContextMenu::new("m", vec![ContextMenuSection::new(vec![rename, delete])])
            .width(f32::NAN)
            .width(-10.0);
        assert_eq!(m.width_px, DEFAULT_MENU_WIDTH_PX);
        assert_eq!(ContextMenu::new("m2", vec![]).width(248.0).width_px, 248.0);

        let (a, b) = (ElementId::from("menu-a"), ElementId::from("menu-b"));
        assert_ne!(item_id(&a, 0, 0, "pin"), item_id(&b, 0, 0, "pin"));
        assert_ne!(item_id(&a, 0, 0, "pin"), item_id(&a, 1, 0, "pin"));

        for mode in ThemeMode::ALL {
            let (surface, hairline) = popover_tokens(mode);
            assert!((surface.a - 0.98).abs() < 1e-5);
            assert!(hairline.a > 0.0 && hairline.a <= 0.11);
        }
    }
}
