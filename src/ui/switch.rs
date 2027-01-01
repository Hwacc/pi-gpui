//! An on/off switch, as on the Settings page.

use gpui::{App, Div, ElementId, Stateful, div, prelude::*, px};

use super::scale::ui_px;
use super::theme::ActiveTheme as _;

/// A switch that is `on` or not; the caller adds the click.
pub fn switch(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<Div> {
    let colors = &cx.theme().colors;
    // The switch sits beside scaled labels and scales as one piece, width
    // included. Its knob fills the track inside the 1 px border and 2 px
    // padding, which stay as they are.
    let knob = ui_px(20., cx) - px(2. * (1. + 2.));
    div()
        .id(id)
        .flex_none()
        .w(ui_px(34., cx))
        .h(ui_px(20., cx))
        .p(px(2.))
        .flex()
        .items_center()
        .when(on, |this| this.justify_end())
        .rounded_full()
        .border_1()
        .cursor_pointer()
        .map(|this| {
            if on {
                this.bg(colors.text_accent).border_color(colors.text_accent)
            } else {
                this.bg(colors.element_background)
                    .border_color(colors.border)
            }
        })
        .child(div().size(knob).rounded_full().bg(if on {
            colors.editor_background
        } else {
            colors.icon_muted
        }))
}
