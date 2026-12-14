//! Native GPUI collapsible disclosure row with 36px header and animated chevron.

use std::f32::consts::FRAC_PI_2;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, ElementId, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, PathBuilder, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, point, px,
};

use crate::components::read_theme_or_default;
use crate::theme_context::to_gpui_hsla;

type ToggleHandler = Rc<dyn Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static>;

/// Collapsible disclosure section with a `36px` header, optional count/meta badges,
/// smooth `0..90°` chevron rotation (respecting `reduce_motion`), and expandable children.
#[derive(IntoElement)]
pub struct DisclosureRow {
    id: ElementId,
    title: SharedString,
    count: Option<usize>,
    meta: Option<SharedString>,
    open: bool,
    chevron_progress: f32,
    on_toggle: Option<ToggleHandler>,
    children: Vec<AnyElement>,
}

impl DisclosureRow {
    /// Creates a new [`DisclosureRow`] with the given `id` and `title`.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            count: None,
            meta: None,
            open: false,
            chevron_progress: 0.0,
            on_toggle: None,
            children: Vec::new(),
        }
    }

    /// Displays a numeric badge beside the title.
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// Displays trailing metadata text on the right side of the header.
    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    /// Sets whether the disclosure body is expanded.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self.chevron_progress = if open { 1.0 } else { 0.0 };
        self
    }

    /// Sets the spring/animation progress in `0.0..=1.0` for the 90° chevron rotation.
    pub fn chevron_progress(mut self, progress: f32) -> Self {
        self.chevron_progress = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else if self.open {
            1.0
        } else {
            0.0
        };
        self
    }

    /// Registers a callback invoked with the next open state when the header is clicked.
    pub fn on_toggle(
        mut self,
        handler: impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// Appends a child element revealed when `open` is `true`.
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    /// Appends multiple child elements revealed when `open` is `true`.
    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children
            .extend(children.into_iter().map(IntoElement::into_any_element));
        self
    }

    /// Returns whether this disclosure row is currently open.
    pub const fn is_open(&self) -> bool {
        self.open
    }
}

/// Computes the chevron rotation angle in radians (`0.0` pointing right to `PI/2` pointing down).
/// When `reduce_motion` is `true`, snaps directly to the target open/closed angle.
pub fn resolved_chevron_angle_rad(open: bool, chevron_progress: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || !chevron_progress.is_finite() {
        if open { FRAC_PI_2 } else { 0.0 }
    } else {
        chevron_progress.clamp(0.0, 1.0) * FRAC_PI_2
    }
}

fn render_chevron(angle_rad: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_bounds, _window, _cx| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
            let cx = bounds.origin.x + bounds.size.width * 0.5;
            let cy = bounds.origin.y + bounds.size.height * 0.5;
            let s = f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.28;
            let (sin_a, cos_a) = angle_rad.sin_cos();

            let rot = |dx: f32, dy: f32| {
                point(
                    cx + px(dx * cos_a - dy * sin_a),
                    cy + px(dx * sin_a + dy * cos_a),
                )
            };

            let mut builder = PathBuilder::stroke(px(1.5));
            builder.move_to(rot(-s * 0.5, -s));
            builder.line_to(rot(s * 0.65, 0.0));
            builder.line_to(rot(-s * 0.5, s));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(14.0))
}

impl RenderOnce for DisclosureRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let hover_bg = to_gpui_hsla(c.hover);
        let angle =
            resolved_chevron_angle_rad(self.open, self.chevron_progress, theme.reduce_motion);
        let next_open = !self.open;

        let mut leading = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(render_chevron(angle, to_gpui_hsla(c.ink_muted)))
            .child(
                div()
                    .text_size(px(theme.tokens.typography.body))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.ink))
                    .child(self.title),
            );

        if let Some(count) = self.count {
            leading = leading.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(theme.tokens.radii.pill))
                    .bg(to_gpui_hsla(c.hover))
                    .text_size(px(theme.tokens.typography.micro))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(count.to_string()),
            );
        }

        let mut header = div()
            .id(self.id)
            .h(px(36.0))
            .w_full()
            .px(px(10.0))
            .rounded(px(theme.tokens.radii.sm))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .child(leading);

        if let Some(meta) = self.meta {
            header = header.child(
                div()
                    .text_size(px(theme.tokens.typography.caption))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(meta),
            );
        }

        if let Some(on_toggle) = self.on_toggle {
            header = header.on_click(move |event, window, cx| {
                on_toggle(next_open, event, window, cx);
            });
        }

        let mut root = div().w_full().flex().flex_col().child(header);
        if self.open && !self.children.is_empty() {
            let mut body = div()
                .w_full()
                .pl(px(22.0))
                .pr(px(6.0))
                .pb(px(6.0))
                .flex()
                .flex_col()
                .gap(px(4.0));
            for child in self.children {
                body = body.child(child);
            }
            root = root.child(body);
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chevron_angle_interpolates_or_snaps_with_reduce_motion() {
        assert_eq!(resolved_chevron_angle_rad(false, 0.0, false), 0.0);
        assert!((resolved_chevron_angle_rad(true, 0.5, false) - FRAC_PI_2 * 0.5).abs() < 1e-6);
        assert!((resolved_chevron_angle_rad(true, 1.0, false) - FRAC_PI_2).abs() < 1e-6);
        // Clamped out-of-range progress
        assert!((resolved_chevron_angle_rad(true, 2.0, false) - FRAC_PI_2).abs() < 1e-6);
        assert_eq!(resolved_chevron_angle_rad(false, -1.0, false), 0.0);
        // Reduce motion and non-finite progress snap to open/closed state
        assert!((resolved_chevron_angle_rad(true, 0.2, true) - FRAC_PI_2).abs() < 1e-6);
        assert_eq!(resolved_chevron_angle_rad(false, 0.8, true), 0.0);
        assert!((resolved_chevron_angle_rad(true, f32::NAN, false) - FRAC_PI_2).abs() < 1e-6);
        assert_eq!(resolved_chevron_angle_rad(false, f32::INFINITY, false), 0.0);
    }

    #[test]
    fn disclosure_row_tracks_open_state() {
        let row = DisclosureRow::new("diff-section", "Changed files")
            .count(4)
            .meta("+128 -14")
            .open(true);
        assert!(row.is_open());
        assert_eq!(row.count, Some(4));
        assert_eq!(row.chevron_progress, 1.0);
    }
}
