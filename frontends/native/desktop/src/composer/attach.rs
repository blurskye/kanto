//! The "+" button and its menu: "Upload files…" and "Saved files". Choosing a row
//! closes the menu and asks the chat to do the work.

use super::{Composer, ComposerEvent, Menu};
use crate::{
    chat::transcript::CopyTooltip,
    dropdown::{self, Placement},
    icons,
    theme::{px, Theme, ROW},
};
use gpui::{div, prelude::*, AnyElement, ClickEvent, Context, Window};

/// The menu's natural height: two 28px rows, 4px padding and the hairline. A menu opens above
/// the button when it would not fit below it.
const MENU_HEIGHT: f32 = 2. * ROW + 8. + 2.;

/// The web keeps 16px between a menu and the window edge.
const EDGE_GAP: f32 = 16.;

impl Composer {
    pub(super) fn attach_control(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let open = self.menu == Some(Menu::Attach);
        let trigger = self.attach_trigger(theme, cx);
        let menu = open.then(|| menu_panel(theme, cx));
        dropdown::floating(
            trigger,
            menu,
            self.attach_placement(window),
            px(8.),
            cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| this.close_menu(window, cx)),
        )
    }

    fn attach_trigger(&self, theme: Theme, cx: &mut Context<Self>) -> crate::motion::Feedback {
        crate::motion::feedback(
            div().id("composer-add"),
            gpui::transparent_black(),
            theme.hover,
            theme.hover,
            theme.motion,
        )
        .focus_outline(theme.secondary)
        .focus_outline_style(1.5, 1., ROW / 2.)
        .colored_child(theme.secondary, theme.text, theme.text, move |ink| {
            icons::icon(icons::PLUS, px(21.), ink).into_any_element()
        })
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(ROW))
        .h(px(ROW))
        .rounded_full()
        .cursor_pointer()
        .tooltip(|_, cx| cx.new(|_| CopyTooltip("Add files")).into())
        .child(dropdown::measure(self.attach_bounds.clone()))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle(Menu::Attach, cx)))
    }

    /// Below the button unless the menu does not fit there and fits above it.
    /// Before the button has been painted once, the menu opens below.
    fn attach_placement(&self, window: &Window) -> Placement {
        let Some(button) = self.attach_bounds.get() else {
            return Placement::Below { end: false };
        };
        let viewport = window.viewport_size();
        let below = viewport.height - button.bottom() - px(EDGE_GAP);
        let above = button.top() - px(EDGE_GAP);
        if below < px(MENU_HEIGHT) && above > below {
            Placement::Above { end: false }
        } else {
            Placement::Below { end: false }
        }
    }
}

fn menu_panel(theme: Theme, cx: &mut Context<Composer>) -> AnyElement {
    dropdown::surface(theme)
        .w(px(280.))
        .child(menu_row(
            icons::PLUS,
            "Upload files…",
            theme,
            ComposerEvent::UploadFiles,
            cx,
        ))
        .child(menu_row(
            icons::FOLDER,
            "Saved files",
            theme,
            ComposerEvent::SavedFiles,
            cx,
        ))
        .into_any_element()
}

/// The web's `composer-menu-row`: the shared 28px menu row. Choosing it closes the menu and
/// emits `event`.
fn menu_row(
    glyph: &'static str,
    label: &'static str,
    theme: Theme,
    event: ComposerEvent,
    cx: &mut Context<Composer>,
) -> impl IntoElement {
    dropdown::row(label, theme)
        .child(dropdown::row_icon(glyph, theme))
        .child(label)
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.close_menu(window, cx);
            cx.emit(event.clone());
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn opening_files_does_not_fill_the_add_button(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let composer = cx.new(Composer::new);
        composer.update(cx, |composer, cx| {
            composer.menu = Some(Menu::Attach);
            let trigger = composer.attach_trigger(Theme::dark(), cx);
            assert_eq!(
                trigger.background_target(false, false, false),
                gpui::transparent_black()
            );
        });
    }
}
