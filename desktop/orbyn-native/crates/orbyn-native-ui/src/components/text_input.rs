//! Native GPUI 0.3.0 single-line and multi-line text input with IME, UTF-8/UTF-16, and clipboard.

use std::ops::{Deref, Range};
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Point, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, UTF16Selection as U16Sel, Window as W, canvas, div, px,
};

use crate::components::read_theme_or_default;
use crate::theme_context::{semantic_tints, to_gpui_hsla};

type TextCallback = Rc<dyn Fn(&str, &mut App) + 'static>;
type Cx<'a> = Context<'a, TextInputState>;
type R = Range<usize>;
type OptR = Option<R>;
type Bx = Bounds<Pixels>;
type Pt = Point<Pixels>;

/// Events emitted by [`TextInputState`] for subscribers using `cx.subscribe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputEvent {
    Change(String),
    Submit(String),
}

/// Pure UTF-8 text buffer with selection, IME marked range, and UTF-16 offset mapping.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextInputBuffer {
    text: String,
    selected: R,
    reversed: bool,
    marked: OptR,
    multiline: bool,
}

impl TextInputBuffer {
    pub fn new(multiline: bool) -> Self {
        Self {
            multiline,
            ..Default::default()
        }
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
    pub fn is_multiline(&self) -> bool {
        self.multiline
    }
    pub fn selection(&self) -> R {
        self.selected.clone()
    }
    pub fn selected_text(&self) -> &str {
        &self.text[self.selected.clone()]
    }
    pub fn cursor(&self) -> usize {
        let s = &self.selected;
        if self.reversed { s.start } else { s.end }
    }
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.replace(0..self.text.len(), &text.into(), None);
    }
    pub fn insert_text(&mut self, text: &str) -> bool {
        let r = self.marked.clone().unwrap_or_else(|| self.selected.clone());
        self.replace(r, text, None)
    }
    pub fn backspace(&mut self) -> bool {
        self.delete_dir(false)
    }
    pub fn delete_forward(&mut self) -> bool {
        self.delete_dir(true)
    }
    pub fn move_left(&mut self, extend: bool) {
        self.move_step(false, extend);
    }
    pub fn move_right(&mut self, extend: bool) {
        self.move_step(true, extend);
    }
    pub fn move_home(&mut self, extend: bool) {
        let (t, c) = (&self.text, self.cursor());
        let p = if self.multiline {
            t[..c].rfind('\n').map_or(0, |i| i + 1)
        } else {
            0
        };
        self.move_to(p, extend);
    }
    pub fn move_end(&mut self, extend: bool) {
        let (t, c) = (&self.text, self.cursor());
        let p = if self.multiline {
            t[c..].find('\n').map_or(t.len(), |i| c + i)
        } else {
            t.len()
        };
        self.move_to(p, extend);
    }
    pub fn select_all(&mut self) {
        self.selected = 0..self.text.len();
        self.reversed = false;
    }
    pub fn cut_selection(&mut self) -> Option<String> {
        (!self.selected.is_empty()).then(|| {
            let cut = self.selected_text().to_owned();
            self.replace(self.selected.clone(), "", None);
            cut
        })
    }
    pub fn offset_from_utf16(&self, o: usize) -> usize {
        utf16_to_utf8(&self.text, o)
    }
    pub fn offset_to_utf16(&self, o: usize) -> usize {
        self.text[..self.clamp(o)].encode_utf16().count()
    }
    pub fn range_from_utf16(&self, r: &R) -> R {
        let s = self.offset_from_utf16(r.start);
        s..self.offset_from_utf16(r.end).max(s)
    }
    pub fn range_to_utf16(&self, r: &R) -> R {
        let s = self.offset_to_utf16(r.start);
        s..self.offset_to_utf16(r.end).max(s)
    }
    fn clamp(&self, o: usize) -> usize {
        let mut i = o.min(self.text.len());
        while !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }
    fn delete_dir(&mut self, fwd: bool) -> bool {
        let (s, e) = (self.selected.start, self.selected.end);
        let r = match (s != e, fwd) {
            (true, _) => s..e,
            (false, false) if s > 0 => self.step_char(s, false)..s,
            (false, true) if e < self.text.len() => e..self.step_char(e, true),
            _ => return false,
        };
        self.replace(r, "", None)
    }
    fn move_step(&mut self, fwd: bool, extend: bool) {
        let t = match (extend, self.selected.is_empty(), fwd) {
            (false, false, true) => self.selected.end,
            (false, false, false) => self.selected.start,
            _ => self.step_char(self.cursor(), fwd),
        };
        self.move_to(t, extend);
    }
    fn replace(&mut self, r: R, text: &str, mark: Option<Option<&R>>) -> bool {
        let (s, e) = (self.clamp(r.start), self.clamp(r.end));
        let e = e.max(s);
        let rep = text.replace("\r\n", "\n").replace('\r', "\n");
        let rep = if self.multiline {
            rep
        } else {
            rep.replace('\n', " ")
        };
        let rep_end = s + rep.len();
        self.text.replace_range(s..e, &rep);
        self.marked = (mark.is_some() && !rep.is_empty()).then_some(s..rep_end);
        self.selected = mark.flatten().map_or(rep_end..rep_end, |u| {
            let rs = utf16_to_utf8(&rep, u.start);
            (s + rs)..(s + utf16_to_utf8(&rep, u.end).max(rs))
        });
        self.reversed = false;
        s != e || !rep.is_empty()
    }
    fn step_char(&self, o: usize, fwd: bool) -> usize {
        let (t, c) = (&self.text, self.clamp(o));
        match fwd {
            true => t[c..]
                .chars()
                .next()
                .map_or(t.len(), |ch| c + ch.len_utf8()),
            false => t[..c].char_indices().next_back().map_or(0, |(i, _)| i),
        }
    }
    fn move_to(&mut self, t: usize, extend: bool) {
        let (lo, hi) = (self.selected.start, self.selected.end);
        let a = if self.reversed { hi } else { lo };
        self.reversed = extend && t < a;
        self.selected = if extend { t.min(a)..t.max(a) } else { t..t };
    }
}

fn utf16_to_utf8(s: &str, target: usize) -> usize {
    let (mut u8_i, mut u16_i) = (0, 0);
    for ch in s.chars() {
        if u16_i >= target {
            break;
        }
        u16_i += ch.len_utf16();
        u8_i += ch.len_utf8();
    }
    u8_i
}

/// Stateful GPUI entity backing [`TextInput`], implementing [`Focusable`] and [`EntityInputHandler`].
pub struct TextInputState {
    focus_handle: FocusHandle,
    placeholder: SharedString,
    buffer: TextInputBuffer,
    on_change: Option<TextCallback>,
    on_submit: Option<TextCallback>,
}

impl Deref for TextInputState {
    type Target = TextInputBuffer;
    fn deref(&self) -> &Self::Target {
        &self.buffer
    }
}

impl TextInputState {
    pub fn new(cx: &mut Cx<'_>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            placeholder: placeholder.into(),
            buffer: TextInputBuffer::new(false),
            on_change: None,
            on_submit: None,
        }
    }
    pub fn single_line(cx: &mut Cx<'_>, ph: impl Into<SharedString>) -> Self {
        Self::new(cx, ph)
    }
    pub fn multiline(cx: &mut Cx<'_>, ph: impl Into<SharedString>) -> Self {
        Self::new(cx, ph).multiline_mode(true)
    }
    pub fn placeholder(mut self, ph: impl Into<SharedString>) -> Self {
        self.placeholder = ph.into();
        self
    }
    pub fn set_placeholder(&mut self, ph: impl Into<SharedString>, cx: &mut Cx<'_>) {
        self.placeholder = ph.into();
        cx.notify();
    }
    pub fn value(mut self, text: impl Into<String>) -> Self {
        self.buffer.set_text(text);
        self
    }
    pub fn on_change(mut self, f: impl Fn(&str, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
    pub fn on_submit(mut self, f: impl Fn(&str, &mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(f));
        self
    }
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }
    pub fn multiline_mode(mut self, multi: bool) -> Self {
        self.buffer.multiline = multi;
        if !multi {
            self.buffer.set_text(self.buffer.text.clone());
        }
        self
    }
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Cx<'_>) {
        self.buffer.set_text(text);
        self.emit(false, cx);
        cx.notify();
    }
    pub fn clear(&mut self, cx: &mut Cx<'_>) {
        if !self.buffer.is_empty() {
            self.set_text("", cx);
        }
    }
    /// Handles navigation, editing, submit, and clipboard shortcuts; printable chars use [`EntityInputHandler`].
    pub fn handle_key_down(&mut self, ev: &KeyDownEvent, _: &mut W, cx: &mut Cx<'_>) {
        let (key, m) = (ev.keystroke.key.as_str(), ev.keystroke.modifiers);
        let mut mutated = false;
        match ((m.platform || m.control) && !m.alt, key) {
            (true, "a") => self.buffer.select_all(),
            (true, "c") => {
                let s = self.buffer.selected_text();
                if !s.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(s.into()));
                }
            }
            (true, "x") => {
                if let Some(c) = self.buffer.cut_selection() {
                    cx.write_to_clipboard(ClipboardItem::new_string(c));
                    mutated = true;
                }
            }
            (true, "v") => {
                let clip = cx.read_from_clipboard().and_then(|i| i.text());
                mutated = clip.is_some_and(|t| self.buffer.insert_text(&t));
            }
            (false, "backspace") => mutated = self.buffer.backspace(),
            (false, "delete") => mutated = self.buffer.delete_forward(),
            (false, "left") => self.buffer.move_left(m.shift),
            (false, "right") => self.buffer.move_right(m.shift),
            (false, "home") => self.buffer.move_home(m.shift),
            (false, "end") => self.buffer.move_end(m.shift),
            (false, "enter") if self.buffer.multiline && m.shift => {
                mutated = self.buffer.insert_text("\n")
            }
            (false, "enter") => self.emit(true, cx),
            _ => return,
        }
        if mutated {
            self.emit(false, cx);
        }
        cx.notify();
        cx.stop_propagation();
    }
    fn emit(&self, submit: bool, cx: &mut Cx<'_>) {
        let t = self.buffer.text().to_owned();
        let (ev, cb) = match submit {
            true => (TextInputEvent::Submit(t.clone()), self.on_submit.clone()),
            false => (TextInputEvent::Change(t.clone()), self.on_change.clone()),
        };
        cx.emit(ev);
        if let Some(cb) = cb {
            cb(&t, cx);
        }
    }
    fn apply(&mut self, r: OptR, s: &str, mark: Option<Option<&R>>, cx: &mut Cx<'_>) {
        let b = &self.buffer;
        let u8r = r
            .map(|x| b.range_from_utf16(&x))
            .or_else(|| b.marked.clone())
            .unwrap_or_else(|| b.selected.clone());
        if self.buffer.replace(u8r, s, mark) {
            self.emit(false, cx);
        }
        cx.notify();
    }
}

impl EventEmitter<TextInputEvent> for TextInputState {}
impl Focusable for TextInputState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextInputState {
    fn text_for_range(&mut self, r: R, a: &mut OptR, _: &mut W, _: &mut Cx<'_>) -> Option<String> {
        let u8r = self.buffer.range_from_utf16(&r);
        a.replace(self.buffer.range_to_utf16(&u8r));
        Some(self.buffer.text[u8r].to_owned())
    }
    fn selected_text_range(&mut self, _: bool, _: &mut W, _: &mut Cx<'_>) -> Option<U16Sel> {
        let range = self.buffer.range_to_utf16(&self.buffer.selected);
        Some(U16Sel {
            range,
            reversed: self.buffer.reversed,
        })
    }
    fn marked_text_range(&self, _: &mut W, _: &mut Cx<'_>) -> OptR {
        let b = &self.buffer;
        b.marked.as_ref().map(|r| b.range_to_utf16(r))
    }
    fn unmark_text(&mut self, _: &mut W, cx: &mut Cx<'_>) {
        self.buffer.marked = None;
        cx.notify();
    }
    fn replace_text_in_range(&mut self, r: OptR, t: &str, _: &mut W, cx: &mut Cx<'_>) {
        self.apply(r, t, None, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: OptR,
        t: &str,
        s: OptR,
        _: &mut W,
        cx: &mut Cx<'_>,
    ) {
        self.apply(r, t, Some(s.as_ref()), cx);
    }
    fn bounds_for_range(&mut self, _: R, b: Bx, _: &mut W, _: &mut Cx<'_>) -> Option<Bx> {
        Some(b)
    }
    fn character_index_for_point(&mut self, _: Pt, _: &mut W, _: &mut Cx<'_>) -> Option<usize> {
        Some(self.buffer.offset_to_utf16(self.buffer.cursor()))
    }
    fn set_selected_text_range(&mut self, r: R, _: &mut W, cx: &mut Cx<'_>) {
        self.buffer.selected = self.buffer.range_from_utf16(&r);
        self.buffer.reversed = false;
        cx.notify();
    }
    fn text_length_utf16(&mut self, _: &mut W, _: &mut Cx<'_>) -> Option<usize> {
        Some(self.buffer.offset_to_utf16(self.buffer.text.len()))
    }
}

/// Native GPUI single-line or multi-line text input element bound to [`TextInputState`].
#[derive(IntoElement)]
pub struct TextInput {
    id: ElementId,
    state: Entity<TextInputState>,
    min_height: Option<f32>,
    max_height: Option<f32>,
    disabled: bool,
    borderless: bool,
}

impl TextInput {
    pub fn new(id: impl Into<ElementId>, state: &Entity<TextInputState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            min_height: None,
            max_height: None,
            disabled: false,
            borderless: false,
        }
    }
    pub fn min_height(mut self, height_px: f32) -> Self {
        self.min_height = Some(height_px);
        self
    }
    pub fn max_height(mut self, height_px: f32) -> Self {
        self.max_height = Some(height_px);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// Removes the inner rounded box, background fill, and border/focus ring so the
    /// input embeds seamlessly inside a parent pill or floating composer container.
    pub fn borderless(mut self, borderless: bool) -> Self {
        self.borderless = borderless;
        self
    }
}

fn resolved_min_height(explicit: Option<f32>, multiline: bool, borderless: bool) -> f32 {
    explicit.unwrap_or(if multiline {
        64.0
    } else if borderless {
        18.0
    } else {
        32.0
    })
}

impl RenderOnce for TextInput {
    fn render(self, window: &mut W, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let (c, tints) = (&theme.tokens.colors, semantic_tints(theme.mode));
        let s = self.state.read(cx);
        let fh = s.focus_handle.clone();
        let (multi, sel, cur) = (s.is_multiline(), s.selection(), s.cursor());
        let focused = !self.disabled && fh.is_focused(window);
        let sel_bg = tints.accent.alpha(0.24);
        let caret = || div().w(px(1.5)).h(px(16.0)).bg(tints.accent);
        let row_el = || {
            div()
                .flex()
                .items_center()
                .min_h(px(18.0))
                .when(!multi, |r| r.whitespace_nowrap())
        };
        let hi_el = |t: &str| div().bg(sel_bg).rounded_sm().child(t.to_owned());

        let mut content = div().w_full().flex().flex_col().gap(px(2.0));
        if s.is_empty() {
            let ph = div()
                .text_color(to_gpui_hsla(c.ink_muted))
                .child(s.placeholder.clone());
            content = content.child(row_el().when(focused, |r| r.child(caret())).child(ph));
        } else {
            let mut off = 0;
            for line in s.text().split('\n') {
                let end = off + line.len();
                let has_sel = !sel.is_empty() && sel.start < end && sel.end > off;
                let row = if has_sel || (focused && cur >= off && cur <= end) {
                    let (rs, re) = match has_sel {
                        true => (
                            sel.start.clamp(off, end) - off,
                            sel.end.clamp(off, end) - off,
                        ),
                        false => (cur - off, cur - off),
                    };
                    row_el()
                        .when(rs > 0, |r| r.child(line[..rs].to_owned()))
                        .when(focused && cur == off + rs, |r| r.child(caret()))
                        .when(re > rs, |r| r.child(hi_el(&line[rs..re])))
                        .when(focused && cur == off + re && re != rs, |r| r.child(caret()))
                        .when(re < line.len(), |r| r.child(line[re..].to_owned()))
                } else {
                    row_el().when(!line.is_empty(), |r| r.child(line.to_owned()))
                };
                content = content.child(row);
                off = end + 1;
            }
        }

        let min_h = resolved_min_height(self.min_height, multi, self.borderless);
        let bdr = to_gpui_hsla(c.border_strong);
        let root = div()
            .id(self.id)
            .relative()
            .w_full()
            .min_h(px(min_h))
            .when(!multi, |el| el.overflow_hidden())
            .when_some(self.max_height, |el, h| {
                el.max_h(px(h)).when(multi, |e| e.overflow_y_scroll())
            })
            .when(!self.borderless, |el| {
                el.px(px(10.0))
                    .py(px(if multi { 8.0 } else { 6.0 }))
                    .rounded(px(theme.tokens.radii.md))
                    .bg(to_gpui_hsla(c.elevated))
                    .border_1()
                    .border_color(if focused { tints.accent } else { bdr })
            })
            .when(self.borderless && multi, |el| el.px(px(2.0)).py(px(2.0)))
            .text_size(px(13.0))
            .text_color(to_gpui_hsla(c.ink))
            .child(content);
        if self.disabled {
            return root.opacity(0.48).cursor_default();
        }
        let (fh_c, fh_i, st_k, st_i) = (fh.clone(), fh.clone(), self.state.clone(), self.state);
        let overlay = canvas(
            |_, _, _| {},
            move |b, _, w, cx| w.handle_input(&fh_i, ElementInputHandler::new(b, st_i.clone()), cx),
        );
        root.cursor_text()
            .track_focus(&fh)
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&fh_c, cx))
            .on_key_down(move |ev, w, cx| st_k.update(cx, |s, cx| s.handle_key_down(ev, w, cx)))
            .child(overlay.absolute().inset_0())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_nav_selection_utf16_and_multiline() {
        let mut b = TextInputBuffer::new(false);
        assert!(b.insert_text("hello"));
        (0..2).for_each(|_| b.move_left(false));
        assert!(b.backspace() && b.delete_forward() && b.text() == "heo" && b.cursor() == 2);
        b.move_home(false);
        assert_eq!(b.cursor(), 0);
        b.move_end(false);
        assert_eq!(b.cursor(), 3);
        b.set_text("hello world");
        b.move_home(false);
        (0..5).for_each(|_| b.move_right(true));
        assert_eq!((b.selected_text(), b.selection()), ("hello", 0..5));
        assert!(b.insert_text("hi") && b.text() == "hi world" && b.cursor() == 2);
        b.set_text("héllo 🚀世界");
        assert_eq!(b.offset_to_utf16(b.text().len()), 10);
        for (i, _) in b.text().char_indices() {
            assert_eq!(b.offset_from_utf16(b.offset_to_utf16(i)), i);
        }
        assert_eq!(b.offset_from_utf16(10), b.text().len());
        (0..2).for_each(|_| b.move_left(false));
        assert!(b.backspace() && b.text() == "héllo 世界");
        b.set_text("a\r\nb\nc");
        b.select_all();
        assert_eq!(b.selected_text(), "a b c");
        assert_eq!(b.cut_selection().as_deref(), Some("a b c"));
        assert!(b.is_empty());
        let mut m = TextInputBuffer::new(true);
        assert!(m.insert_text("a\r\nb") && m.insert_text("\nc") && m.text() == "a\nb\nc");
        m.move_home(false);
        assert_eq!(m.cursor(), 4);
        m.move_end(false);
        assert_eq!(m.cursor(), 5);
    }

    #[test]
    fn borderless_min_height_defaults_for_embedded_containers() {
        assert_eq!(resolved_min_height(None, false, false), 32.0);
        assert_eq!(resolved_min_height(None, false, true), 18.0);
        assert_eq!(resolved_min_height(None, true, false), 64.0);
        assert_eq!(resolved_min_height(None, true, true), 64.0);
        assert_eq!(resolved_min_height(Some(44.0), true, true), 44.0);
    }
}
