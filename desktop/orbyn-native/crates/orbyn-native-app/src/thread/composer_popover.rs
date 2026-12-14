//! Upward-opening multi-provider model picker popover for [`super::MultiProviderComposer`].

use std::rc::Rc;

use gpui::{
    App, BoxShadow, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, div, hsla, point, px,
};
use orbyn_native_ui::{
    OrbynThemeContext, ProviderKind, ProviderLogo, semantic_tints, to_gpui_hsla,
};

use crate::thread::composer::{ModelOption, SelectModelHandler, ToggleModelMenuHandler};

/// Filters `catalog` by an optional provider tab (`None` keeps all providers).
pub fn filter_catalog_by_provider(
    catalog: &[ModelOption],
    provider_filter: Option<ProviderKind>,
) -> Vec<&ModelOption> {
    catalog
        .iter()
        .filter(|opt| provider_filter.is_none_or(|p| opt.provider == p))
        .collect()
}

/// Resolves the display label for `(provider, model_id)` in `catalog`, falling back to `model_id`.
pub fn resolve_model_label(
    catalog: &[ModelOption],
    provider: ProviderKind,
    model_id: &str,
) -> SharedString {
    catalog
        .iter()
        .find(|opt| opt.provider == provider && opt.model_id.as_ref() == model_id)
        .map(|opt| opt.label.clone())
        .unwrap_or_else(|| model_id.to_owned().into())
}

/// Persistent UI state for the composer model picker popover.
pub(crate) struct PopoverFilterState {
    pub provider_filter: Option<ProviderKind>,
    pub scroll_handle: ScrollHandle,
}

impl PopoverFilterState {
    pub fn new() -> Self {
        Self {
            provider_filter: None,
            scroll_handle: ScrollHandle::new(),
        }
    }
}

pub(crate) struct ModelPopoverProps<'a> {
    pub catalog: &'a [ModelOption],
    pub selected_provider: ProviderKind,
    pub selected_model_id: &'a SharedString,
    pub filter_state: Entity<PopoverFilterState>,
    pub on_select_model: Option<SelectModelHandler>,
    pub on_toggle_model_menu: Option<ToggleModelMenuHandler>,
}

fn provider_tab_pill(
    id: impl Into<SharedString>,
    label: &'static str,
    provider: Option<ProviderKind>,
    active: bool,
    theme: &OrbynThemeContext,
    filter_state: Entity<PopoverFilterState>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let t = theme.tokens.typography;
    let r = theme.tokens.radii;
    let tints = semantic_tints(theme.mode);
    let hover_bg = to_gpui_hsla(c.hover);

    let mut pill = div()
        .id(id.into())
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(r.pill))
        .border_1()
        .border_color(if active {
            tints.accent_border
        } else {
            to_gpui_hsla(c.border)
        })
        .bg(if active {
            tints.accent_bg
        } else {
            to_gpui_hsla(c.surface)
        })
        .flex()
        .items_center()
        .gap(px(4.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg));

    if let Some(kind) = provider {
        pill = pill.child(ProviderLogo::new(kind).size(12.0));
    }

    pill.child(
        div()
            .text_size(px(t.micro))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if active {
                tints.accent
            } else {
                to_gpui_hsla(c.ink_muted)
            })
            .child(label),
    )
    .on_click(move |_ev, _w, cx| {
        cx.stop_propagation();
        filter_state.update(cx, |state, cx| {
            state.provider_filter = provider;
            cx.notify();
        });
    })
}

/// Renders the upward-opening multi-provider model picker popover anchored above the trigger.
pub(crate) fn render_model_popover(
    props: ModelPopoverProps<'_>,
    theme: &OrbynThemeContext,
    cx: &App,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let t = theme.tokens.typography;
    let r = theme.tokens.radii;
    let tints = semantic_tints(theme.mode);
    let hover_bg = to_gpui_hsla(c.hover);

    let (active_filter, scroll_handle) = {
        let st = props.filter_state.read(cx);
        (st.provider_filter, st.scroll_handle.clone())
    };

    let mut tabs = div()
        .w_full()
        .p(px(8.0))
        .border_b_1()
        .border_color(to_gpui_hsla(c.border))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.0))
        .child(provider_tab_pill(
            "composer-popover-tab-all",
            "All",
            None,
            active_filter.is_none(),
            theme,
            props.filter_state.clone(),
        ));

    for kind in ProviderKind::ALL {
        tabs = tabs.child(provider_tab_pill(
            format!("composer-popover-tab-{}", kind.id()),
            kind.label(),
            Some(kind),
            active_filter == Some(kind),
            theme,
            props.filter_state.clone(),
        ));
    }

    let filtered = filter_catalog_by_provider(props.catalog, active_filter);
    let mut list = div()
        .id("composer-model-popover-list")
        .w_full()
        .max_h(px(200.0))
        .overflow_y_scroll()
        .track_scroll(&scroll_handle)
        .p(px(4.0))
        .flex()
        .flex_col()
        .gap(px(2.0));

    for (idx, opt) in filtered.into_iter().enumerate() {
        let is_selected =
            opt.provider == props.selected_provider && &opt.model_id == props.selected_model_id;
        let provider = opt.provider;
        let model_id = opt.model_id.clone();
        let on_select = props.on_select_model.as_ref().map(Rc::clone);
        let on_toggle = props.on_toggle_model_menu.as_ref().map(Rc::clone);

        let mut row = div()
            .id(SharedString::from(format!(
                "composer-model-opt-{idx}-{}-{}",
                opt.provider.id(),
                opt.model_id
            )))
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(r.sm))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(ProviderLogo::new(opt.provider).size(15.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(t.meta))
                                    .font_weight(if is_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(to_gpui_hsla(c.ink))
                                    .child(opt.label.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(t.micro))
                                    .text_color(to_gpui_hsla(c.ink_muted))
                                    .child(format!("{} · {}", opt.provider.label(), opt.model_id)),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(14.0))
                    .text_size(px(t.meta))
                    .text_color(tints.accent)
                    .child(if is_selected { "✓" } else { "" }),
            );

        if is_selected {
            row = row.bg(to_gpui_hsla(c.active));
        }

        row = row.on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            if let Some(select_cb) = on_select.as_ref() {
                select_cb(provider, &model_id, window, cx);
            }
            if let Some(toggle_cb) = on_toggle.as_ref() {
                toggle_cb(false, window, cx);
            }
        });

        list = list.child(row);
    }

    div()
        .id("composer-model-popover")
        .occlude()
        .on_click(|_ev, _w, cx| cx.stop_propagation())
        .absolute()
        .bottom(px(38.0))
        .left_0()
        .w(px(360.0))
        .max_h(px(280.0))
        .overflow_y_scroll()
        .rounded(px(r.md))
        .bg(tints.popover_surface)
        .border_1()
        .border_color(to_gpui_hsla(c.border_strong))
        .shadow(vec![BoxShadow {
            color: hsla(
                0.0,
                0.0,
                0.0,
                if theme.mode.is_dark() { 0.45 } else { 0.14 },
            ),
            offset: point(px(0.0), px(-4.0)),
            blur_radius: px(16.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .flex()
        .flex_col()
        .child(tabs)
        .child(list)
}
