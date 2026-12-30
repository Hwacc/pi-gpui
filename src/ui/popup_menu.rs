//! A popup menu over a right-click, like Zed's context menus: a bordered
//! panel of rows floating above the view that opened it.

use gpui::{
    App, ClickEvent, ElementId, MouseButton, Pixels, Point, SharedString, Window, anchored,
    deferred, div, prelude::*, px,
};

use super::icon::{Icon, IconName, IconSize};
use super::label::{Label, LabelSize};
use super::scale::ui_px;
use super::theme::{ActiveTheme as _, Color};
use super::{h_flex, v_flex};

const ROW_HEIGHT: f32 = 28.;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type DismissHandler = Box<dyn Fn(&mut Window, &mut App) + 'static>;

enum Entry {
    Item {
        id: ElementId,
        icon: IconName,
        label: SharedString,
        color: Color,
        on_click: ClickHandler,
    },
    Separator,
}

/// A menu shown at `position` (window coordinates) over everything else. The
/// owner keeps whether it is open and closes it in [`PopupMenu::on_dismiss`].
#[derive(IntoElement)]
pub struct PopupMenu {
    id: ElementId,
    position: Point<Pixels>,
    width: Option<Pixels>,
    entries: Vec<Entry>,
    on_dismiss: Option<DismissHandler>,
}

impl PopupMenu {
    pub fn new(id: impl Into<ElementId>, position: Point<Pixels>) -> Self {
        Self {
            id: id.into(),
            position,
            width: None,
            entries: Vec::new(),
            on_dismiss: None,
        }
    }

    /// Width of the panel; its rows fit the longest label without one.
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// Called when a press lands outside the menu.
    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Box::new(handler));
        self
    }

    /// One row of the panel; `on_click` can close the menu through its owner.
    pub fn item(
        self,
        id: impl Into<ElementId>,
        icon: IconName,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.push_item(id, icon, label, Color::Default, Box::new(on_click))
    }

    /// A row whose icon and label take `color`, e.g. a destructive action.
    pub fn item_colored(
        self,
        id: impl Into<ElementId>,
        icon: IconName,
        label: impl Into<SharedString>,
        color: Color,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.push_item(id, icon, label, color, Box::new(on_click))
    }

    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Separator);
        self
    }

    fn push_item(
        mut self,
        id: impl Into<ElementId>,
        icon: IconName,
        label: impl Into<SharedString>,
        color: Color,
        on_click: ClickHandler,
    ) -> Self {
        self.entries.push(Entry::Item {
            id: id.into(),
            icon,
            label: label.into(),
            color,
            on_click,
        });
        self
    }
}

impl RenderOnce for PopupMenu {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.theme().colors.clone();
        deferred(
            anchored().position(self.position).child(
                v_flex()
                    .id(self.id)
                    .when_some(self.width, |this, width| this.w(width))
                    .p(px(4.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.elevated_surface_background)
                    .shadow_lg()
                    .occlude()
                    // A press on the menu must not reach what is under it.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when_some(self.on_dismiss, |this, on_dismiss| {
                        this.on_mouse_down_out(move |_, window, cx| on_dismiss(window, cx))
                    })
                    .children(self.entries.into_iter().map(|entry| {
                        match entry {
                            Entry::Separator => div()
                                .my(px(4.))
                                .h(px(1.))
                                .bg(colors.border_variant)
                                .into_any_element(),
                            Entry::Item {
                                id,
                                icon,
                                label,
                                color,
                                on_click,
                            } => h_flex()
                                .id(id)
                                .h(ui_px(ROW_HEIGHT, cx))
                                .px(px(8.))
                                .gap(px(8.))
                                .rounded(px(5.))
                                .cursor_pointer()
                                .hover(|style| style.bg(colors.element_hover))
                                .child(Icon::new(icon).size(IconSize::XSmall).color(color))
                                .child(Label::new(label).size(LabelSize::Small).color(color))
                                .on_click(on_click)
                                .into_any_element(),
                        }
                    })),
            ),
        )
        .with_priority(1)
    }
}
