//! Overlay scrollbars for GPUI scroll containers.
//!
//! GPUI only *scrolls*: `overflow_*_scroll()` divs and `uniform_list` react to the wheel and the
//! trackpad, but nothing is ever drawn to show the position or to let the user drag it. Zed paints
//! its own bars in `crates/ui/src/components/scrollbar.rs` as a custom [`Element`] that is placed
//! *after* the scrolled element, so by the time it prepaints, the scroll handle already holds this
//! frame's `offset` / `max_offset`. This module is a compact version of the same technique:
//!
//! * the element is absolutely positioned over its parent (which must be `.relative()`),
//! * each visible thumb inserts a `BlockMouseExceptScroll` hitbox (the thumb's stretch of the
//!   edge strip), so it can be dragged while the wheel still reaches the list underneath and the
//!   rest of the edge stays clickable for the rows,
//! * drag / hover state lives in GPUI element state keyed by the element id.
//!
//! Usage: `div().relative().child(scrolled.track_scroll(&handle)).child(scrollbar::vertical(id, &handle, t))`.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Div, Edges, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, Length, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Position,
    ScrollHandle, Style, Styled, UniformListScrollHandle, Window, div, fill, point, px, relative,
    size,
};

use crate::theme::Theme;

/// Thumb thickness.
const THICKNESS: Pixels = px(6.);
/// Gap between the thumb and the edges of its strip.
const PADDING: Pixels = px(3.);
/// Shortest thumb, so very long files keep a grabbable handle.
const MIN_THUMB: Pixels = px(28.);

/// Anything GPUI can scroll and report the scroll position of.
pub trait ScrollSource: 'static + Clone {
    /// Current offset; it is `<= 0` on both axes (content moves up/left as you scroll).
    fn offset(&self) -> Point<Pixels>;
    /// Largest scroll distance on each axis (`content - viewport`, `>= 0`).
    fn max_offset(&self) -> Point<Pixels>;
    fn set_offset(&self, offset: Point<Pixels>);
}

impl ScrollSource for ScrollHandle {
    fn offset(&self) -> Point<Pixels> {
        ScrollHandle::offset(self)
    }

    fn max_offset(&self) -> Point<Pixels> {
        ScrollHandle::max_offset(self)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        ScrollHandle::set_offset(self, offset);
    }
}

impl ScrollSource for UniformListScrollHandle {
    fn offset(&self) -> Point<Pixels> {
        self.0.borrow().base_handle.offset()
    }

    fn max_offset(&self) -> Point<Pixels> {
        self.0.borrow().base_handle.max_offset()
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.0.borrow().base_handle.set_offset(offset);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Axis {
    Vertical,
    Horizontal,
}

impl Axis {
    fn along(self, p: Point<Pixels>) -> Pixels {
        match self {
            Axis::Vertical => p.y,
            Axis::Horizontal => p.x,
        }
    }

    fn start(self, b: &Bounds<Pixels>) -> Pixels {
        match self {
            Axis::Vertical => b.top(),
            Axis::Horizontal => b.left(),
        }
    }

    fn len(self, b: &Bounds<Pixels>) -> Pixels {
        match self {
            Axis::Vertical => b.size.height,
            Axis::Horizontal => b.size.width,
        }
    }
}

#[derive(Clone, Copy)]
struct Colors {
    thumb: Hsla,
    thumb_hover: Hsla,
    thumb_active: Hsla,
    track: Hsla,
}

impl Colors {
    fn from_theme(t: &Theme) -> Self {
        // Neutral (text-tinted) thumbs read well on every panel of both themes; hover/drag
        // only raise the opacity, like Zed's `scrollbar_thumb_*` colors.
        let base = t.text_secondary;
        Self {
            thumb: base.opacity(if t.is_dark { 0.30 } else { 0.38 }),
            thumb_hover: base.opacity(if t.is_dark { 0.50 } else { 0.58 }),
            thumb_active: base.opacity(if t.is_dark { 0.66 } else { 0.72 }),
            track: base.opacity(if t.is_dark { 0.07 } else { 0.09 }),
        }
    }
}

/// Mouse state that survives between frames (stored as GPUI element state).
#[derive(Default)]
struct BarState {
    /// Axis being dragged and where inside the thumb it was grabbed.
    drag: Option<(Axis, Pixels)>,
    /// Bar under the pointer.
    hovered: Option<Axis>,
    /// Pointer anywhere over the scrolled area.
    area_hovered: bool,
}

#[derive(Clone)]
struct Bar {
    axis: Axis,
    /// Full strip along the edge (hover / drag background).
    track: Bounds<Pixels>,
    /// Inner range the thumb travels along.
    rail: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    hitbox: Hitbox,
}

pub struct Layout {
    state: Rc<RefCell<BarState>>,
    area: Hitbox,
    bars: Vec<Bar>,
}

/// Overlay scrollbars for one scroll handle. See the module docs.
pub struct Scrollbars<H: ScrollSource> {
    id: ElementId,
    handle: H,
    vertical: bool,
    horizontal: bool,
    colors: Colors,
}

/// Vertical bar only (lists and panels).
pub fn vertical<H: ScrollSource>(id: impl Into<ElementId>, handle: &H, t: &Theme) -> Scrollbars<H> {
    Scrollbars {
        id: id.into(),
        handle: handle.clone(),
        vertical: true,
        horizontal: false,
        colors: Colors::from_theme(t),
    }
}

/// Vertical and horizontal bars (code and diff viewers). Each one only shows when that axis
/// actually overflows.
pub fn both<H: ScrollSource>(id: impl Into<ElementId>, handle: &H, t: &Theme) -> Scrollbars<H> {
    Scrollbars {
        horizontal: true,
        ..vertical(id, handle, t)
    }
}

/// Flex child that takes the remaining space of a column, holds one scrolled element (which
/// should fill it: `.size_full()` or `.flex_1()`) and overlays its scrollbars.
pub fn frame(content: impl IntoElement, bars: impl IntoElement) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .overflow_hidden()
        .child(content)
        .child(bars)
}

/// Moves the scroll position so that the thumb's grab point follows `pointer`.
fn scroll_to_pointer<H: ScrollSource>(handle: &H, bar: &Bar, pointer: Pixels, grab: Pixels) {
    let axis = bar.axis;
    let travel = axis.len(&bar.rail) - axis.len(&bar.thumb);
    let progress = if travel > Pixels::ZERO {
        ((pointer - grab - axis.start(&bar.rail)) / travel).clamp(0., 1.)
    } else {
        0.
    };
    let max = handle.max_offset();
    let mut offset = handle.offset();
    match axis {
        Axis::Vertical => offset.y = -(max.y * progress),
        Axis::Horizontal => offset.x = -(max.x * progress),
    }
    handle.set_offset(offset);
}

impl<H: ScrollSource> Scrollbars<H> {
    fn layout_bar(
        &self,
        axis: Axis,
        bounds: Bounds<Pixels>,
        reserve_corner: bool,
        window: &mut Window,
    ) -> Option<Bar> {
        let offset = self.handle.offset();
        let max = self.handle.max_offset();
        let strip = THICKNESS + PADDING * 2.;
        let corner = if reserve_corner { strip } else { Pixels::ZERO };
        let (track, viewport, max_along, scrolled) = match axis {
            Axis::Vertical => (
                Bounds::new(
                    point(bounds.right() - strip, bounds.top()),
                    size(strip, bounds.size.height - corner),
                ),
                bounds.size.height,
                max.y,
                -offset.y,
            ),
            Axis::Horizontal => (
                Bounds::new(
                    point(bounds.left(), bounds.bottom() - strip),
                    size(bounds.size.width - corner, strip),
                ),
                bounds.size.width,
                max.x,
                -offset.x,
            ),
        };
        let rail = Bounds::new(
            point(track.left() + PADDING, track.top() + PADDING),
            size(
                track.size.width - PADDING * 2.,
                track.size.height - PADDING * 2.,
            ),
        );
        let rail_len = axis.len(&rail);
        if rail_len < MIN_THUMB || viewport <= Pixels::ZERO {
            return None;
        }
        let thumb_len = (rail_len * (viewport / (viewport + max_along)))
            .max(MIN_THUMB)
            .min(rail_len);
        let progress = (scrolled / max_along).clamp(0., 1.);
        let thumb_start = axis.start(&rail) + (rail_len - thumb_len) * progress;
        let thumb = match axis {
            Axis::Vertical => Bounds::new(
                point(rail.left(), thumb_start),
                size(rail.size.width, thumb_len),
            ),
            Axis::Horizontal => Bounds::new(
                point(thumb_start, rail.top()),
                size(thumb_len, rail.size.height),
            ),
        };
        Some(Bar {
            axis,
            track,
            rail,
            thumb,
            // Only the thumb's stretch of the strip takes the mouse (like Zed's bars without a
            // track): the rest of the edge keeps working for the rows underneath (e.g. the
            // "solo" pills of the refs list). Full strip thickness keeps it easy to grab.
            hitbox: window.insert_hitbox(
                match axis {
                    Axis::Vertical => Bounds::new(
                        point(track.left(), thumb.top()),
                        size(track.size.width, thumb.size.height),
                    ),
                    Axis::Horizontal => Bounds::new(
                        point(thumb.left(), track.top()),
                        size(thumb.size.width, track.size.height),
                    ),
                },
                HitboxBehavior::BlockMouseExceptScroll,
            ),
        })
    }
}

impl<H: ScrollSource> Element for Scrollbars<H> {
    type RequestLayoutState = ();
    type PrepaintState = Option<Layout>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Cover the parent exactly, without taking part in its flex layout.
        let style = Style {
            position: Position::Absolute,
            inset: Edges::all(Length::from(px(0.))),
            size: size(relative(1.), relative(1.)).map(Into::into),
            ..Default::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let state: Rc<RefCell<BarState>> = match id {
            Some(id) => window.with_element_state(id, |state: Option<Rc<RefCell<BarState>>>, _| {
                let state = state.unwrap_or_default();
                (state.clone(), state)
            }),
            None => Rc::default(),
        };

        let max = self.handle.max_offset();
        // Sub-pixel overflow (rounding) must not flash a bar.
        let show_v = self.vertical && max.y > px(0.5);
        let show_h = self.horizontal && max.x > px(0.5);
        if !show_v && !show_h {
            // Nothing to draw; also forget a drag whose content stopped overflowing.
            state.borrow_mut().drag = None;
            return None;
        }

        // Inserted first so it never blocks the content or the bars (Normal = pass-through).
        let area = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let mut bars = Vec::with_capacity(2);
        if show_v && let Some(bar) = self.layout_bar(Axis::Vertical, bounds, show_h, window) {
            bars.push(bar);
        }
        if show_h && let Some(bar) = self.layout_bar(Axis::Horizontal, bounds, show_v, window) {
            bars.push(bar);
        }
        Some(Layout { state, area, bars })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let Some(Layout { state, area, bars }) = prepaint.take() else {
            return;
        };
        let colors = self.colors;
        {
            let s = state.borrow();
            for bar in &bars {
                let dragging = s.drag.map(|(axis, _)| axis) == Some(bar.axis);
                let hovered = s.hovered == Some(bar.axis);
                if dragging || hovered {
                    window.paint_quad(fill(bar.track, colors.track));
                }
                let color = if dragging {
                    colors.thumb_active
                } else if hovered {
                    colors.thumb_hover
                } else if s.area_hovered {
                    colors.thumb
                } else {
                    // Resting: still visible (the user must see that it scrolls), but quiet.
                    colors.thumb.opacity(0.6)
                };
                window.paint_quad(fill(bar.thumb, color).corner_radii(THICKNESS / 2.));
                if s.drag.is_some() {
                    window.set_window_cursor_style(CursorStyle::Arrow);
                } else {
                    window.set_cursor_style(CursorStyle::Arrow, &bar.hitbox);
                }
            }
        }

        let bars = Rc::new(bars);
        // Like GPUI's own wheel listener: redraw only the view that owns the scrolled element.
        let view = window.current_view();

        window.on_mouse_event({
            let state = state.clone();
            let bars = bars.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                let Some(bar) = bars.iter().find(|bar| bar.hitbox.is_hovered(window)) else {
                    return;
                };
                let axis = bar.axis;
                let pointer = axis.along(event.position);
                // The hitbox spans exactly the thumb along the axis.
                let grab = (pointer - axis.start(&bar.thumb)).clamp(px(0.), axis.len(&bar.thumb));
                state.borrow_mut().drag = Some((axis, grab));
                cx.stop_propagation();
                cx.notify(view);
            }
        });

        window.on_mouse_event({
            let state = state.clone();
            let bars = bars.clone();
            let handle = self.handle.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                let drag = state.borrow().drag;
                if let Some((axis, grab)) = drag {
                    // Capture phase: keep following the pointer even outside the bar/window.
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if !event.dragging() {
                        state.borrow_mut().drag = None;
                        cx.notify(view);
                        return;
                    }
                    if let Some(bar) = bars.iter().find(|bar| bar.axis == axis) {
                        scroll_to_pointer(&handle, bar, axis.along(event.position), grab);
                        cx.notify(view);
                    }
                    cx.stop_propagation();
                    return;
                }
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let hovered = bars
                    .iter()
                    .find(|bar| bar.hitbox.is_hovered(window))
                    .map(|bar| bar.axis);
                let area_hovered = area.is_hovered(window);
                let mut s = state.borrow_mut();
                if s.hovered != hovered || s.area_hovered != area_hovered {
                    s.hovered = hovered;
                    s.area_hovered = area_hovered;
                    cx.notify(view);
                }
            }
        });

        window.on_mouse_event({
            let state = state.clone();
            move |event: &MouseUpEvent, phase, _window, cx| {
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && state.borrow().drag.is_some()
                {
                    state.borrow_mut().drag = None;
                    cx.notify(view);
                }
            }
        });
    }
}
