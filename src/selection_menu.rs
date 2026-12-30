//! What the menu over a selection offers: copy it, or quote it into the
//! composer.

use gpui::{AnyElement, Entity, Pixels, Point, SharedString};

use crate::selectable::{SelectionEvent, TextSelection};
use crate::ui::prelude::*;

/// The text the menu acts on.
pub(crate) struct SelectedText {
    /// Markdown when the selection is part of a rendered answer, the text as
    /// it reads when it is a plain block.
    pub text: SharedString,
    pub markdown: bool,
}

/// The menu at `position`, over the selection of `selection` it belongs to.
pub(crate) fn menu(
    position: Point<Pixels>,
    selected: SelectedText,
    selection: &Entity<TextSelection>,
) -> AnyElement {
    let dismiss = selection.clone();
    let copy = selection.clone();
    let copy_text = selected.text.clone();
    let quote = selection.clone();
    let copy_label = if selected.markdown {
        t!("chat-copy-as-markdown")
    } else {
        t!("menu-copy")
    };
    PopupMenu::new("selection-menu", position)
        .on_dismiss(move |_, cx| {
            dismiss.update(cx, |selection, cx| {
                selection.dismiss_menu(cx);
            });
        })
        .item(
            "copy-selection",
            IconName::Copy,
            copy_label,
            move |_, _, cx| {
                crate::platform::write_clipboard(cx, copy_text.to_string());
                copy.update(cx, |selection, cx| {
                    selection.dismiss_menu(cx);
                });
            },
        )
        .item(
            "quote-selection",
            IconName::Quote,
            t!("chat-quote-selection"),
            move |_, _, cx| {
                let text = selected.text.clone();
                quote.update(cx, |selection, cx| {
                    selection.dismiss_menu(cx);
                    cx.emit(SelectionEvent::Quote(text));
                });
            },
        )
        .into_any_element()
}
