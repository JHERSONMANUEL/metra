//! A virtual list with its scrollbar and its drag past the edge, the same in every screen.

/// A virtual list inside `frame` (which gives it its size). Its scrollbar, drawn only when the
/// rows do not fit, sits at the left over the row numbers, so it never covers a value. A drag
/// that reaches the top or bottom edge moves the list a row at a time, so marking by dragging
/// goes on past the rows in sight.
pub fn scrolled(frame: gpui_kit::Div, list: gpui_kit::UniformList, scroll: &gpui_kit::UniformListScrollHandle) -> gpui_kit::Div {
    use gpui_kit::component::scroll::ScrollableElement;
    use gpui_kit::{InteractiveElement, MouseButton, MouseMoveEvent, ParentElement, Styled, div, px};
    /// How close to an edge a drag starts moving the list, and how far each move goes.
    const EDGE: f32 = 24.;
    const STEP: f32 = 30.;
    let base = scroll.0.borrow().base_handle.clone();
    frame.relative().child(list.track_scroll(scroll).size_full()).child(div().absolute().top_0().bottom_0().left_0().w(px(10.)).vertical_scrollbar(scroll)).on_mouse_move(
        move |event: &MouseMoveEvent, window, _| {
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let (bounds, mut offset) = (base.bounds(), base.offset());
            // Over the scrollbar the drag is the scrollbar's own.
            if event.position.x < bounds.left() + px(10.) {
                return;
            }
            if event.position.y > bounds.bottom() - px(EDGE) {
                offset.y = (offset.y - px(STEP)).max(-base.max_offset().y);
            } else if event.position.y < bounds.top() + px(EDGE) {
                offset.y = (offset.y + px(STEP)).min(px(0.));
            } else {
                return;
            }
            base.set_offset(offset);
            window.refresh();
        },
    )
}
