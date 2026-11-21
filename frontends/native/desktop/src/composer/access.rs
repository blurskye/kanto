//! The access control: a shield and the level, and a menu that picks the level for runs in
//! this chat.

use super::{Composer, Menu};
use crate::{
    chat::transcript::CopyTooltip,
    dropdown::{self, Placement},
    icons,
    theme::{px, Theme, RADIUS, ROW, TEXT_SMALL},
};
use gpui::{div, prelude::*, AnyElement, ClickEvent, Context, MouseDownEvent, SharedString};
use kanto_contracts::runs::access::AccessScope;

const LEVELS: [AccessScope; 4] = [
    AccessScope::ReadOnly,
    AccessScope::WorkspaceWrite,
    AccessScope::AutoReview,
    AccessScope::FullAccess,
];

impl Composer {
    pub(super) fn access_control(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let open = self.menu == Some(Menu::Access);
        let trigger = self.access_trigger(theme, cx);
        let menu = open.then(|| self.menu_panel(theme, cx));
        dropdown::floating(
            trigger,
            menu,
            Placement::Above { end: false },
            px(6.),
            cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_menu(window, cx)),
        )
    }

    fn access_trigger(&self, theme: Theme, cx: &mut Context<Self>) -> crate::motion::Feedback {
        // A shield, the level and a chevron: the "Access:" prefix is left out on the wide layout.
        crate::motion::feedback(
            div().id("composer-access"),
            gpui::transparent_black(),
            theme.hover,
            theme.hover,
            theme.motion,
        )
        .focus_outline(theme.secondary)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(ROW))
        .px(px(8.))
        .rounded(px(RADIUS))
        .text_size(px(TEXT_SMALL))
        .line_height(px(16.))
        .text_color(theme.secondary)
        .whitespace_nowrap()
        .cursor_pointer()
        .tooltip(|_, cx| cx.new(|_| CopyTooltip("Access")).into())
        .child(icons::icon(icons::SHIELD, px(13.), theme.muted))
        .child(access_label(self.state.access))
        .child(icons::icon(icons::CHEVRON_DOWN, px(13.), theme.muted))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle(Menu::Access, cx)))
    }

    fn menu_panel(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = dropdown::surface(theme).w(px(320.));
        for scope in LEVELS {
            panel = panel.child(option_row(scope, self.state.access == scope, theme, cx));
        }
        panel
            .children(self.preference_error(true).map(|message| {
                div()
                    .m(px(8.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(theme.danger)
                    .child(message)
            }))
            .into_any_element()
    }
}

/// One level: its icon, its name with a short hint on the same line, and the check when chosen.
fn option_row(
    scope: AccessScope,
    chosen: bool,
    theme: Theme,
    cx: &mut Context<Composer>,
) -> impl IntoElement {
    dropdown::row(
        SharedString::from(format!("access-{}", scope.as_str())),
        theme,
    )
    .child(dropdown::row_icon(access_icon(scope), theme))
    .child(dropdown::label(
        access_label(scope),
        Some(hint(scope).into()),
        theme,
    ))
    .when(chosen, |row| row.child(dropdown::row_check(theme)))
    .on_click(
        cx.listener(move |this, _: &ClickEvent, window, cx| this.choose_access(scope, window, cx)),
    )
}

fn access_icon(scope: AccessScope) -> &'static str {
    match scope {
        AccessScope::ReadOnly => icons::EYE,
        AccessScope::WorkspaceWrite => icons::FOLDER,
        AccessScope::AutoReview => icons::SET_USERS,
        AccessScope::FullAccess => icons::MONITOR,
    }
}

pub(super) fn access_label(scope: AccessScope) -> &'static str {
    match scope {
        AccessScope::ReadOnly => "Read only",
        AccessScope::WorkspaceWrite => "Workspace write",
        AccessScope::AutoReview => "Auto-review",
        AccessScope::FullAccess => "Full access",
    }
}

/// The short hint beside each level, as the web's access menu shows it.
fn hint(scope: AccessScope) -> &'static str {
    match scope {
        AccessScope::ReadOnly => "Changes nothing",
        AccessScope::WorkspaceWrite => "Edits, runs commands",
        AccessScope::AutoReview => "Reviewed",
        AccessScope::FullAccess => "Anywhere",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn opening_access_does_not_fill_its_trigger(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let composer = cx.new(Composer::new);
        composer.update(cx, |composer, cx| {
            composer.menu = Some(Menu::Access);
            let trigger = composer.access_trigger(Theme::dark(), cx);
            assert_eq!(
                trigger.background_target(false, false, false),
                gpui::transparent_black()
            );
        });
    }
}
