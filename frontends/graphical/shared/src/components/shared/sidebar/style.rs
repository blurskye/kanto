//! Small source stylesheet; no Tailwind/CSS compilation required to include it.
use dioxus::prelude::*;

#[component]
pub(crate) fn ShellParityStyle() -> Element {
    #[cfg(all(target_os = "android", feature = "remote-client"))]
    {
        // Match the app's existing Android stylesheet bridge: asset! URLs and
        // document::Style do not deliver style text on that renderer.
        return rsx! { style { dangerous_inner_html: include_str!("../../../../assets/shell-parity.css") } };
    }
    #[cfg(not(all(target_os = "android", feature = "remote-client")))]
    rsx! { document::Stylesheet { href: asset!("/assets/shell-parity.css") } }
}
