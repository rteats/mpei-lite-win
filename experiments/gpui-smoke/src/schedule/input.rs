//! Single-line GPUI search editor, including the platform text-input bridge.
use gpui::{
    App, Bounds, Context, CursorStyle, Element, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, GlobalElementId, InspectorElementId, KeyDownEvent, LayoutId, MouseButton, Pixels,
    Point, ShapedLine, Style, TextRun, UTF16Selection, Window, div, fill, point, prelude::*, px,
    relative, rgb,
};
use std::ops::Range;

pub struct QueryInput {
    pub focus: FocusHandle,
    text: String,
    placeholder: gpui::SharedString,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    layout: Option<(ShapedLine, Bounds<Pixels>, Pixels)>,
}

impl QueryInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: String::new(),
            placeholder: "Группа, преподаватель или аудитория".into(),
            anchor: 0,
            caret: 0,
            marked: None,
            layout: None,
        }
    }

    pub fn set_alias(&mut self, value: &str, placeholder: &str, cx: &mut Context<Self>) {
        self.placeholder = placeholder.to_owned().into();
        self.text = value.to_owned();
        self.anchor = 0;
        self.caret = self.text.len();
        self.marked = None;
        self.layout = None;
        cx.notify();
    }

    pub fn prefill(&mut self, value: &str, cx: &mut Context<Self>) -> String {
        self.text.clear();
        self.anchor = 0;
        self.caret = 0;
        self.marked = None;
        self.layout = None;
        self.replacement(None, value);
        cx.notify();
        self.text.clone()
    }

    pub fn committed(&self) -> Option<&str> {
        self.marked.is_none().then_some(&self.text)
    }

    fn selected(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn byte(&self, utf16: usize) -> usize {
        let mut units = 0;
        for (byte, ch) in self.text.char_indices() {
            if units >= utf16 {
                return byte;
            }
            units += ch.len_utf16();
        }
        self.text.len()
    }

    fn units(&self, byte: usize) -> usize {
        self.text[..byte].encode_utf16().count()
    }

    fn replacement(&mut self, range: Option<Range<usize>>, new_text: &str) -> Range<usize> {
        let range = range
            .map(|r| self.byte(r.start)..self.byte(r.end))
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.selected());
        let available = 160usize
            .saturating_sub(self.text.chars().count() - self.text[range.clone()].chars().count());
        let safe: String = new_text
            .chars()
            .filter(|ch| !ch.is_control())
            .take(available)
            .collect();
        let start = range.start;
        self.text.replace_range(range, &safe);
        let end = start + safe.len();
        self.anchor = end;
        self.caret = end;
        self.marked = None;
        start..end
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = event.keystroke.modifiers;
        if m.alt || m.function {
            return;
        }
        let key = event.keystroke.key.as_str();
        if m.control || m.platform {
            match key {
                "a" => {
                    self.anchor = 0;
                    self.caret = self.text.len();
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.replace_text_in_range(None, &text, window, cx);
                    }
                }
                "x" | "c" => {
                    if self.anchor != self.caret {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            self.text[self.selected()].to_owned(),
                        ));
                        if key == "x" {
                            self.replace_text_in_range(None, "", window, cx);
                        }
                    }
                }
                _ => return,
            }
        } else {
            let prev = self.text[..self.caret]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i);
            let next = self.caret
                + self.text[self.caret..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
            let selected = self.selected();
            match key {
                "backspace" | "delete" => {
                    if selected.is_empty() {
                        self.anchor = if key == "backspace" { prev } else { next };
                    }
                    self.replace_text_in_range(None, "", window, cx);
                }
                "left" | "right" | "home" | "end" => {
                    self.caret = match key {
                        "home" => 0,
                        "end" => self.text.len(),
                        "left" if m.shift || selected.is_empty() => prev,
                        "right" if m.shift || selected.is_empty() => next,
                        "left" => selected.start,
                        _ => selected.end,
                    };
                    if !m.shift {
                        self.anchor = self.caret;
                    }
                }
                _ => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl EntityInputHandler for QueryInput {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.byte(r.start)..self.byte(r.end);
        *actual = Some(self.units(r.start)..self.units(r.end));
        Some(self.text[r].into())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let r = self.selected();
        Some(UTF16Selection {
            range: self.units(r.start)..self.units(r.end),
            reversed: self.anchor > self.caret,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|r| self.units(r.start)..self.units(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replacement(r, text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marked = self.replacement(r, text);
        if let Some(r) = selection {
            let base = self.units(marked.start);
            self.anchor = self.byte(base.saturating_add(r.start)).min(marked.end);
            self.caret = self.byte(base.saturating_add(r.end)).min(marked.end);
        }
        self.marked = (!marked.is_empty()).then_some(marked);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, bounds, offset) = self.layout.as_ref()?;
        if !self.text.is_empty() && line.text.as_ref() != self.text {
            return None;
        }
        let x = |i| bounds.left() - *offset + line.x_for_index(self.byte(i));
        Some(Bounds::from_corners(
            point(x(r.start), bounds.top()),
            point(x(r.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, bounds, offset) = self.layout.as_ref()?;
        let p = bounds.localize(&p)?;
        if self.text.is_empty() {
            return Some(0);
        }
        if line.text.as_ref() != self.text {
            return None;
        }
        Some(self.units(line.closest_index_for_x(p.x + *offset).min(self.text.len())))
    }
}

impl Render for QueryInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("query-input")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.focus.focus(window);
                    if let Some(i) = this.character_index_for_point(event.position, window, cx) {
                        this.caret = this.byte(i);
                        if !event.modifiers.shift {
                            this.anchor = this.caret;
                        }
                    }
                    cx.notify();
                }),
            )
            .w_full()
            .h(px(42.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(rgb(if self.focus.is_focused(window) {
                0x78a9e3
            } else {
                0x415879
            }))
            .bg(rgb(0x182338))
            .text_size(px(17.))
            .line_height(px(24.))
            .child(QueryLine(cx.entity()))
    }
}

struct QueryLine(Entity<QueryInput>);

impl IntoElement for QueryLine {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for QueryLine {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = w.line_height().into();
        (w.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        let input = self.0.read(cx);
        let focus = input.focus.clone();
        let sel = input.selected();
        let caret = input.caret;
        let marked = input.marked.clone();
        let empty = input.text.is_empty();
        let text: gpui::SharedString = if empty {
            input.placeholder.clone()
        } else {
            input.text.clone().into()
        };
        let style = w.text_style();
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color: if empty {
                rgb(0xa9bad0).into()
            } else {
                style.color
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = w.text_system().shape_line(text, px(17.), &[run], None);
        let offset = (line.x_for_index(caret) - bounds.size.width + px(3.)).max(px(0.));
        let x = |i| bounds.left() - offset + line.x_for_index(i);
        w.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        w.with_content_mask(Some(gpui::ContentMask { bounds }), |w| {
            if focus.is_focused(w) && !sel.is_empty() {
                w.paint_quad(fill(
                    Bounds::from_corners(
                        point(x(sel.start), bounds.top()),
                        point(x(sel.end), bounds.bottom()),
                    ),
                    rgb(0x365782),
                ));
            }
            let _ = line.paint(
                point(bounds.left() - offset, bounds.top()),
                w.line_height(),
                w,
                cx,
            );
            if focus.is_focused(w) {
                if let Some(range) = &marked {
                    w.paint_quad(fill(
                        Bounds::from_corners(
                            point(x(range.start), bounds.bottom() - px(2.)),
                            point(x(range.end), bounds.bottom() - px(1.)),
                        ),
                        rgb(0xa9d0ff),
                    ));
                }
                w.paint_quad(fill(
                    Bounds::from_corners(
                        point(x(caret), bounds.top()),
                        point(x(caret) + px(1.), bounds.bottom()),
                    ),
                    rgb(0xa9d0ff),
                ));
            }
        });
        self.0
            .update(cx, |input, _| input.layout = Some((line, bounds, offset)));
    }
}
