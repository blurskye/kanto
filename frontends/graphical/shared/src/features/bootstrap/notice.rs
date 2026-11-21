//! Background refreshes do not interrupt the shell.
use dioxus::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct RefreshStatus {
    pub error: Signal<Option<String>>,
}

#[component]
pub(crate) fn ConnectionNotice() -> Element {
    rsx! {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AppPlatform;

    #[test]
    fn failed_and_recovered_refreshes_have_no_notice_on_any_platform() {
        fn shell((platform, failed): (AppPlatform, bool)) -> Element {
            use_context_provider(|| platform);
            let error = use_signal(|| failed.then(|| "offline".to_owned()));
            use_context_provider(|| RefreshStatus { error });
            rsx! { ConnectionNotice {} }
        }

        for platform in [AppPlatform::Web, AppPlatform::Desktop, AppPlatform::Mobile] {
            for failed in [true, false] {
                let mut dom = VirtualDom::new_with_props(shell, (platform, failed));
                dom.rebuild_in_place();
                assert!(dioxus::ssr::render(&dom).is_empty());
            }
        }
    }
}
