//! A single entry point; the existing pickers still own selection and search.
use super::*;
use crate::components::shared::icons::IconChevronDown;
use crate::features::conversations::composer::{
    layout::{self, Bounds, MenuPlacement, Slot},
    Cascading,
};

#[component]
pub(super) fn RuntimeControl(
    agent: String,
    model: String,
    provider: String,
    effort: String,
    open: bool,
    on_toggle: EventHandler<()>,
    on_close: EventHandler<()>,
    children: Element,
    #[props(default)] speed: Option<String>,
    #[props(default)] selection: Option<RuntimePickerKind>,
    #[props(default)] on_back: EventHandler<()>,
) -> Element {
    let mut trigger = use_signal(|| None::<MountedEvent>);
    let full_model = format!("{provider}/{model}");
    let mut probes = use_signal(|| [None::<MountedEvent>, None::<MountedEvent>]);
    let mut measured = use_signal(|| None::<(f64, f64)>);
    let mut categories = use_signal(|| None::<MountedEvent>);
    let mut placement = use_signal(|| None::<MenuPlacement>);
    let hovered = use_signal(|| false);
    let geometry = try_use_context::<layout::ComposerLayout>();
    let viewport = try_use_context::<crate::platform::viewport::Viewport>();
    let mut resized = use_signal(|| 0_u64);
    let appearance = try_use_context::<crate::features::appearance::Appearance>();
    // Measure the same typography and spacing as the visible pill. The resource
    // cancels stale reads when labels, fonts, or device scale change.
    let labels = (
        agent.clone(),
        model.clone(),
        provider.clone(),
        effort.clone(),
        speed.clone(),
    );
    let _measurement = use_resource(use_reactive!(|(labels, open)| {
        let _ = (
            &labels,
            resized(),
            geometry.map(|layout| (layout.revision)()),
        );
        let nodes = probes();
        let surface = geometry.and_then(|layout| (layout.surface)());
        let anchor = trigger();
        let categories = categories();
        let active_open = open;
        let viewport = viewport.map(|v| (v.0)()).unwrap_or((1200.0, 800.0));
        let scale = appearance.map(|state| (state.scale)()).unwrap_or(1.0);
        async move {
            let [Some(closed), Some(expanded)] = nodes else {
                return;
            };
            let (Ok(closed), Ok(expanded)) = (
                closed.get_client_rect().await,
                expanded.get_client_rect().await,
            ) else {
                return;
            };
            if let Some(widths) = logical_widths(closed.size.width, expanded.size.width, scale) {
                if *measured.peek() != Some(widths) {
                    measured.set(Some(widths));
                }
                if let Some(geometry) = geometry {
                    geometry.measure(
                        Some(Slot::Runtime),
                        if active_open { widths.1 } else { widths.0 },
                    );
                }
            }
            if let (Some(surface), Some(anchor), Some(categories)) = (surface, anchor, categories) {
                let (Ok(surface), Ok(anchor), Ok(categories)) = (
                    surface.get_client_rect().await,
                    anchor.get_client_rect().await,
                    categories.get_client_rect().await,
                ) else {
                    return;
                };
                let next = layout::runtime_placement(
                    Bounds {
                        left: anchor.origin.x / scale,
                        right: (anchor.origin.x + anchor.size.width) / scale,
                        top: anchor.origin.y / scale,
                    },
                    Bounds {
                        left: (surface.origin.x / scale).max(0.0),
                        right: ((surface.origin.x + surface.size.width) / scale).min(viewport.0),
                        top: 0.0,
                    },
                    categories.size.width / scale,
                );
                if placement
                    .peek()
                    .is_some_and(|previous| previous.cascading && !next.cascading)
                    && *hovered.peek()
                {
                    on_back.call(());
                }
                if *placement.peek() != Some(next) {
                    placement.set(Some(next));
                }
            }
        }
    }));
    let cascading = use_memo(move || placement().is_some_and(|p| p.cascading));
    let selected = use_memo(use_reactive!(|selection| selection));
    use_context_provider(|| Cascading {
        available: cascading,
        selected,
        hovered,
    });
    let sizing = format!("{}{}",
        measured().map(|(closed, expanded)| format!("width:min(100%,{}px);--runtime-closed-width:{closed}px;--runtime-open-width:{expanded}px;", if open { expanded } else { closed })).unwrap_or_default(),
        placement().map(|p| format!("--runtime-room:{}px;--runtime-inset:{}px;--runtime-height:{}px;--runtime-submenu-room:{}px", p.room, p.inset, p.height, p.submenu_room)).unwrap_or_default(),
    );
    rsx! {
        Div { class: "runtime-control", "data-reduced": appearance.is_some_and(|a| a.value().reduce_motion((a.system)())).to_string(), "data-submenu": selection.is_some().to_string(), "data-open": open.to_string(), "data-cascading": cascading().to_string(), style: sizing,
            Button {
                class: "runtime-summary", r#type: "button",
                aria_label: "Choose agent, model and effort", aria_haspopup: "dialog", aria_expanded: open,
                title: if effort.is_empty() { format!("{agent} · {full_model}") } else { format!("{agent} · {full_model} · {effort}") },
                onmounted: move |event| trigger.set(Some(event)),
                onclick: move |_| on_toggle.call(()),
                onkeydown: move |event: KeyboardEvent| {
                    if !open && matches!(event.key(), Key::ArrowUp | Key::ArrowDown) {
                        event.prevent_default(); on_toggle.call(());
                    } else if open && event.key() == Key::Escape && event.default_action_enabled() {
                        // Focus stays on this trigger after a click, so Escape must be handled here too.
                        event.prevent_default(); event.stop_propagation(); on_close.call(());
                    }
                },
                SummaryContents {
                    agent: agent.clone(), provider: provider.clone(), model: model.clone(),
                    effort: effort.clone(), reveal: open,
                }
            }
            for (index, probe_reveal) in [false, true].into_iter().enumerate() {
                Div { class: "runtime-summary runtime-size-probe", aria_hidden: "true", inert: "true",
                    onmounted: move |node| probes.write()[index] = Some(node),
                    onresize: move |_| resized += 1,
                    SummaryContents {
                        agent: agent.clone(), provider: provider.clone(), model: model.clone(),
                        effort: effort.clone(), reveal: probe_reveal,
                    }
                }
            }
            Div { class: "runtime-categories-probe", aria_hidden: "true", inert: "true",
                onmounted: move |node| categories.set(Some(node)), onresize: move |_| resized += 1,
                for (name, value) in [("Agent", agent.clone()), ("Model", full_model.clone()), ("Effort", effort.clone())] {
                    Div { class: "runtime-category",
                        span { class: "runtime-category-name", "{name}" }
                        span { class: "composer-picker-label", "{value}" }
                        IconChevronDown {}
                    }
                }
                if let Some(speed) = speed {
                    Div { class: "runtime-category", span { class: "runtime-category-name", "Speed" } span { class: "composer-picker-label", "{speed}" } IconChevronDown {} }
                }
                Div { class: "runtime-category runtime-advanced", span { "Advanced model settings" } IconChevronDown {} }
            }
            if open {
                Button {
                    class: "runtime-dismiss fixed inset-0 z-[80] border-0 bg-transparent",
                    r#type: "button", tabindex: "-1", aria_hidden: "true", aria_label: "Close model menu",
                    onclick: move |_| { on_close.call(()); restore_mounted_focus(trigger()); },
                }
                Div { class: "runtime-control-menu", role: "dialog", aria_label: "Agent, model and effort", aria_modal: "true", tabindex: "-1",
                    onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && event.default_action_enabled() {
                        event.prevent_default(); event.stop_propagation(); on_close.call(());
                        restore_mounted_focus(trigger());
                    },
                    {children}
                }
            }
        }
    }
}

#[component]
fn SummaryContents(
    agent: String,
    provider: String,
    model: String,
    effort: String,
    reveal: bool,
) -> Element {
    // A missing part is skipped, with its separator, so the pill never shows an empty segment.
    // The provider is clipped while closed, so it counts only with a model name.
    let has_model = !model.is_empty();
    let has_agent = !agent.is_empty();
    rsx! {
        if has_agent {
            span { class: "runtime-summary-agent", "{agent}" }
        }
        if has_agent && has_model {
            span { class: "runtime-summary-separator", aria_hidden: "true", "|" }
        }
        if has_model {
            span { class: "runtime-summary-model",
                if !provider.is_empty() {
                    span {
                        class: "runtime-summary-provider",
                        "data-reveal": reveal.to_string(),
                        aria_hidden: (!reveal).to_string(),
                        span { class: "runtime-summary-provider-text", "{provider}/" }
                    }
                }
                span { class: "runtime-summary-model-name", "{model}" }
            }
        }
        if !effort.is_empty() && (has_agent || has_model) {
            span { class: "runtime-summary-separator", aria_hidden: "true", "|" }
        }
        if !effort.is_empty() {
            span { class: "runtime-summary-effort", "{effort}" }
        }
        IconChevronDown {}
    }
}

fn logical_widths(closed: f64, expanded: f64, scale: f64) -> Option<(f64, f64)> {
    Some((
        layout::logical_length(closed, scale)?.ceil(),
        layout::logical_length(expanded, scale)?.ceil(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_control_keeps_provider_clipped_and_full_tooltip() {
        fn fixture() -> Element {
            rsx! { RuntimeControl {
                agent: "Sisyphus", provider: "OpenAI", model: "GPT", effort: "Medium", open: false,
                on_toggle: |_| {}, on_close: |_| {},
                div { "Not visible while closed" }
            } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for label in ["Sisyphus", "GPT", "Medium"] {
            assert!(html.contains(label));
        }
        assert!(html.contains("runtime-summary-provider"));
        assert!(html.contains("data-reveal=\"false\""));
        assert!(html.contains("class=\"runtime-summary-model-name\">GPT</span>"));
        let visible = html.split("</button>").next().unwrap();
        assert!(!visible.contains(">OpenAI/GPT</span>"));
        assert_eq!(visible.matches(">|</span>").count(), 2);
        assert_eq!(html.matches("<button").count(), 1);
        assert!(!html.contains("Not visible while closed"));
    }

    #[test]
    fn summary_shows_only_the_parts_that_have_a_value() {
        fn fixture() -> Element {
            rsx! {
                SummaryContents { agent: "Sisyphus", provider: "OpenAI", model: "", effort: "Unavailable", reveal: false }
                SummaryContents { agent: "", provider: "", model: "", effort: "Medium", reveal: false }
            }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        let (missing_model, effort_only) = html.split_once("Unavailable").unwrap();
        assert_eq!(missing_model.matches(">|</span>").count(), 1);
        assert!(!missing_model.contains("runtime-summary-model"));
        assert!(!missing_model.contains("OpenAI"));
        assert!(!effort_only.contains(">|</span>"));
        assert!(effort_only.contains(">Medium</span>"));
    }

    #[test]
    fn open_control_releases_the_provider_and_keeps_every_other_label() {
        fn fixture() -> Element {
            rsx! { RuntimeControl {
                agent: "Sisyphus", provider: "OpenAI", model: "GPT", effort: "Medium", open: true,
                on_toggle: |_| {}, on_close: |_| {},
            } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("data-reveal=\"true\""));
        for label in [">Sisyphus</span>", ">GPT</span>", ">Medium</span>"] {
            assert!(html.contains(label), "{label} must stay unaffected");
        }
    }

    #[test]
    fn measured_widths_preserve_small_labels_and_normalize_zoom_without_padding() {
        assert_eq!(logical_widths(101.2, 126.2, 1.0), Some((102.0, 127.0)));
        assert_eq!(logical_widths(202.4, 252.4, 2.0), Some((102.0, 127.0)));
        assert_eq!(logical_widths(0.0, 126.2, 1.0), None);
        assert_eq!(logical_widths(101.2, 126.2, 0.0), None);
        assert_eq!(logical_widths(f64::NAN, 126.2, 1.0), None);
    }

    #[test]
    fn nested_model_search_is_focused_bounded_and_keeps_selection_notices() {
        fn fixture() -> Element {
            rsx! { RuntimeControl {
                agent: "Sisyphus", provider: "Provider", model: "Model 1", effort: "Medium", open: true,
                on_toggle: |_| {}, on_close: |_| {},
                RuntimePicker {
                    kind: RuntimePickerKind::Model, nested: true, label: "Provider/Model 1", aria_label: "Choose model",
                    open: true, disabled: false, selected_value: model_picker_value("provider-id", "1"),
                    options: (0..20).map(|index| RuntimePickerOption {
                        value: model_picker_value("provider-id", &index.to_string()), label: format!("Model {index}"), detail: "Provider · Context".into(),
                        notice: (index == 1).then(|| "Fast mode uses more allowance.".into()),
                    }).collect(),
                    on_toggle: |_| {}, on_close: |_| {}, on_select: |_| {},
                }
            } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Search Model"));
        assert!(html.contains("autofocus"));
        assert!(html.contains("role=\"combobox\""));
        assert!(html.contains("runtime-Model-options-0"));
        assert_eq!(html.matches("role=\"option\"").count(), 20);
        assert!(html.contains("Fast mode uses more allowance."));
        assert!(html.contains(">Model 1</span>"));
        assert!(html.contains("aria-label=\"Providers\""));
        assert!(html.contains("aria-label=\"Favorites\""));
        assert!(html.contains("runtime-strip-item"));
        assert!(html.contains("Ctrl+1"));
        assert!(!html.contains("runtime-option-provider"));
        assert!(html.contains("Model 19"));
        assert!(!html.contains("Speed"));
    }
}
