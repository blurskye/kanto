//! Shared image/default-avatar control. Key editors by profile identity so a
//! dismissed picker cannot publish into a different profile's draft.
use crate::{
    models::AppState,
    primitives::controls::{Button, Div, Form, Input},
};
use dioxus::prelude::*;

#[component]
pub(crate) fn Avatar(value: String, #[props(default)] fallback: String) -> Element {
    let mut broken = use_signal(|| false);
    use_effect(use_reactive!(|value| {
        let _ = value;
        broken.set(false);
    }));
    rsx! {span {class:"profile-avatar",aria_hidden:"true",
        if kanto_contracts::avatars::raster(&value) && !broken() {
            img {src:value,alt:"",draggable:"false",onerror:move |_|broken.set(true)}
        } else if !fallback.is_empty() { "{fallback}" }
        else {crate::components::shared::icons::MatchIcon {name:"agent"}}
    }}
}

#[derive(Clone)]
struct Selection {
    source: super::run_view::Source,
    before: String,
    ticket: super::draft::Edit,
}
impl Selection {
    fn current(&self, value: &str, ticket: &super::draft::Edit, disabled: bool) -> bool {
        !disabled && self.before == value && self.ticket == *ticket && self.source.runtime_current()
    }
}

#[component]
pub(crate) fn AvatarEditor(
    app: Signal<AppState>,
    value: String,
    on_change: EventHandler<String>,
    #[props(default)] disabled: bool,
    #[props(default)] fallback: String,
    #[props(default)] preview_class: String,
    #[props(default)] on_busy: EventHandler<bool>,
    /// Shown instead of the default icon while there is no picture (a bot's face).
    #[props(default)]
    placeholder: Option<Element>,
    /// A rounded square instead of a circle.
    #[props(default)]
    square: bool,
    /// Offers New look on the other corner while there is no picture.
    #[props(default)]
    on_shuffle: Option<EventHandler<()>>,
) -> Element {
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| false);
    let mut ticket = use_signal(super::draft::Edit::default);
    let current = use_memo(use_reactive!(|value| value));
    let blocked = use_memo(use_reactive!(|disabled| disabled));
    use_effect(move || {
        if blocked() {
            ticket.set(Default::default());
            busy.set(false);
            on_busy.call(false);
        }
    });
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    let picker = rsx! {Button {class:"avatar-upload",aria_label:"Change avatar",aria_busy:busy(),disabled:disabled || busy(),onclick:move |_| {
        if blocked() || busy() {return;}
        ticket.set(Default::default());
        let selection = Selection { source:super::run_view::capture(app), before:current(), ticket:ticket() };
        busy.set(true);error.set(false);on_busy.call(true);
        spawn(async move {
            let result=crate::platform::files::avatar().await;
            if !ticket.try_peek().is_ok_and(|now| *now == selection.ticket) {return;}
            busy.set(false);on_busy.call(false);
            if !selection.current(&current(), &ticket(), blocked()) {return;}
            match result {Ok(Some(value))=>on_change.call(value),Ok(None)=>{},Err(_)=>error.set(true)}
        });
    }, AvatarEditPreview {value:value.clone(),fallback,preview_class,placeholder}}};
    #[cfg(not(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )))]
    let picker = {
        // Reuse the attachment owner's actual native/browser return correlation.
        // The avatar owner captures its own profile draft BEFORE default click
        // activation opens the dialog, never from the returned change event.
        use super::attachments::acquisition::{input_name, returned_files, RETURN_TICKET};
        let mut name = use_signal(|| None::<String>);
        use_effect(move || {
            if name.peek().is_none() {
                name.set(Some(input_name()));
            }
        });
        let mut selection = use_signal(|| None::<Selection>);
        let change_name = name();
        let cancel_name = name();
        rsx! {Form {class:"contents",onsubmit:move |event:FormEvent|event.prevent_default(),
            input {r#type:"hidden",name:RETURN_TICKET,value:name()}
            label {class:"avatar-upload",aria_busy:busy(),
                AvatarEditPreview {value:value.clone(),fallback,preview_class,placeholder}
                Input {key:"{change_name:?}",r#type:"file",name:name(),accept:"image/*,.svg",aria_label:"Change avatar",disabled:disabled || busy() || name().is_none(),
                    onclick:move |event:MouseEvent| {
                        if blocked() || busy() || name.peek().is_none() {event.prevent_default();return;}
                        if selection.peek().is_some() {
                            ticket.set(Default::default());selection.set(None);name.set(Some(input_name()));
                            event.prevent_default();return;
                        }
                        ticket.set(Default::default());
                        selection.set(Some(Selection {source:super::run_view::capture(app),before:current(),ticket:ticket()}));
                        busy.set(true);error.set(false);on_busy.call(true);
                    },
                    onkeydown:move |event:KeyboardEvent| {
                        let activating = event.key() == Key::Enter || event.key() == Key::Character(" ".into());
                        if event.is_auto_repeating() && activating {event.prevent_default();}
                    },
                    oncancel:move |_:dioxus::html::CancelEvent| {
                        // Native cancellation is a correlated form return below.
                        // Browser cancellation belongs to this mounted input.
                        #[cfg(target_arch="wasm32")]
                        if name() == cancel_name {
                            selection.set(None);ticket.set(Default::default());name.set(Some(input_name()));
                            busy.set(false);on_busy.call(false);
                        }
                        #[cfg(not(target_arch="wasm32"))]
                        let _ = &cancel_name;
                    },
                    onchange:move |event:FormEvent| {
                        let Some(return_name)=change_name.as_deref() else{return;};
                        let Some(files)=returned_files(&event,return_name) else{return;};
                        if name.peek().as_deref()!=Some(return_name) {return;}
                        let owner=selection.take();name.set(Some(input_name()));
                        let Some(owner)=owner else {busy.set(false);on_busy.call(false);return;};
                        let Some(file)=files.into_iter().next() else {
                            ticket.set(Default::default());busy.set(false);on_busy.call(false);return;
                        };
                        if !owner.current(&current(), &ticket(), blocked()) {
                            busy.set(false);on_busy.call(false);return;
                        }
                        spawn(async move {
                            let result=crate::platform::avatar::photo(file).await;
                            if !ticket.try_peek().is_ok_and(|now| *now == owner.ticket) {return;}
                            busy.set(false);on_busy.call(false);
                            if !owner.current(&current(), &ticket(), blocked()) {return;}
                            match result {Ok(value)=>on_change.call(value),Err(_)=>error.set(true)}
                        });
                    }
                }
            }
        }}
    };
    let pictured = kanto_contracts::avatars::raster(&value);
    rsx! {Div {class:if square {"avatar-editor square"} else {"avatar-editor"},aria_label:"Avatar",
        {picker}
        if let Some(shuffle) = on_shuffle.filter(|_| !pictured) {
            Button {class:"avatar-shuffle",r#type:"button",aria_label:"New look",title:"New look",disabled:disabled || busy(),onclick:move |_|shuffle.call(()),
                svg {view_box:"0 0 24 24",style:"fill:none;stroke:currentColor;stroke-width:1.65;stroke-linecap:round;stroke-linejoin:round",
                    rect {"width":"12","height":"12","x":"2","y":"10","rx":"2","ry":"2"}
                    path {d:"m17.92 14 3.5-3.5a2.24 2.24 0 0 0 0-3l-5-4.92a2.24 2.24 0 0 0-3 0L10 6"}
                    path {d:"M6 18h.01"} path {d:"M10 14h.01"} path {d:"M15 6h.01"} path {d:"M18 9h.01"}
                }
            }
        }
        if kanto_contracts::avatars::raster(&value) {
            Button {class:"avatar-remove",disabled:disabled || busy(),onclick:move |_|{ticket.set(Default::default());error.set(false);on_change.call("agent".into());},"Remove avatar"}
        }
        if busy(){span {class:"text-xs text-kanto-muted",role:"status","Opening image…"}}
        if error(){p {class:"text-xs text-kanto-danger",role:"alert","Couldn’t open this image. Try another photo or SVG."}}
    }}
}

#[component]
fn AvatarEditPreview(
    value: String,
    fallback: String,
    preview_class: String,
    placeholder: Option<Element>,
) -> Element {
    let face = placeholder.filter(|_| !kanto_contracts::avatars::raster(&value));
    rsx! {
        span {class:"avatar-editor-preview {preview_class}",
            if let Some(face) = face {{face}} else {Avatar {value,fallback}}
        }
        span {class:"avatar-camera",aria_hidden:"true",
            svg {view_box:"0 0 24 24",style:crate::components::shared::icons::OUTLINE_ICON_STYLE,
                path {d:"M8 5 9.5 3h5L16 5h4a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h4Z"}
                circle {cx:"12",cy:"12",r:"4"}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_belongs_to_pre_open_runtime_value_and_draft_ticket() {
        fn fixture() -> Element {
            let mut app = use_signal(AppState::default);
            let ticket = super::super::draft::Edit::default();
            let selection = Selection {
                source: super::super::run_view::capture(app),
                before: "agent".into(),
                ticket: ticket.clone(),
            };
            assert!(selection.current("agent", &ticket, false));
            assert!(!selection.current("new image", &ticket, false));
            assert!(!selection.current("agent", &Default::default(), false));
            assert!(!selection.current("agent", &ticket, true));
            let old = app.peek().runtime.selection_epoch.clone();
            app.write().runtime.selection_epoch = Default::default();
            assert!(!selection.current("agent", &ticket, false));
            app.write().runtime.selection_epoch = old;
            app.write().auth.selection_epoch = Default::default();
            assert!(!selection.current("agent", &ticket, false));
            rsx! {}
        }
        VirtualDom::new(fixture).rebuild_in_place();
    }
    #[test]
    fn initial_picker_output_has_no_process_nonce_or_enabled_ssr_acquisition() {
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            rsx! {AvatarEditor {app,value:"agent",fallback:"MP",on_change:|_|{}}}
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Change avatar"));
        assert!(html.contains("MP"));
        assert!(!html.contains("kanto-attachment-picker-"));
        assert!(!html.contains("Remove avatar"));
    }
}
