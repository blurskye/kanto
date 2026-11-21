//! Mobile transcript shell: owns the mobile scroll container and loading
//! state. Message rendering lives in `components::shared::chat`.
use crate::features::conversations::state::ChatMessage;
use crate::features::conversations::transcript::{
    ChatLoadingState, ChatTranscript, TranscriptStyle,
};
use crate::models::AppState;
use dioxus::prelude::*;

const MOBILE_TRANSCRIPT: TranscriptStyle = TranscriptStyle {
    scroll_class: "flex-1 overflow-y-scroll pt-[calc(20px+env(safe-area-inset-top,0px))] pb-6 [scrollbar-width:none] [-webkit-overflow-scrolling:touch] [overscroll-behavior:contain] [&::-webkit-scrollbar]:hidden",
    column_class: "mx-auto flex w-full max-w-[816px] flex-col gap-[18px] px-3.5",
    // Measured composer height keeps keyboard scroll-into-view and anchors
    // clear of the pinned composer without hardcoding a pixel guess.
    scroll_style: "scroll-padding-bottom: calc(var(--mobile-composer-height, 0px) + 16px);",
};

#[component]
pub(crate) fn MobileChatArea(
    app: Signal<AppState>,
    messages: Vec<ChatMessage>,
    mut edge: Signal<Option<(usize, bool)>>,
) -> Element {
    let chat = app.read().chat.selected_chat;
    rsx! {
        style { dangerous_inner_html: include_str!("phone.css") }
        ChatTranscript {
            key: "{chat}", app, messages, style: MOBILE_TRANSCRIPT,
            on_scroll_edge: move |at_bottom| {
                let next = Some((chat, at_bottom));
                if *edge.peek() != next { edge.set(next); }
            },
        }
    }
}

#[component]
pub(crate) fn MobileChatLoadingState() -> Element {
    rsx! {
        ChatLoadingState { class: "chat-loading-state flex min-w-0 flex-1 items-start justify-center px-5 pt-10" }
    }
}
