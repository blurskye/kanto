use super::*;
use crate::composer::ModelChoice;
use gpui::{AppContext, TestAppContext};
use kanto_contracts::providers::{catalog::ModelProtocol, pools::ModelSelection};

fn model(provider: &str, id: &str) -> ModelChoice {
    ModelChoice {
        id: id.into(),
        label: id.into(),
        notice: None,
        efforts: vec![],
        selection: Some(ModelSelection::Direct {
            provider_id: provider.into(),
            account_id: format!("{provider}-account"),
            model_id: id.into(),
            protocol: ModelProtocol::OpenAiResponses,
        }),
    }
}

#[gpui::test]
fn provider_strip_filters_models_and_search_crosses_providers(cx: &mut TestAppContext) {
    let composer = cx.new(Composer::new);
    composer.update(cx, |composer, cx| {
        composer.state.models = Some(vec![model("a", "same"), model("b", "same")]);
        composer.model_provider = Some("a".into());
        let rows = composer.visible_choices(Category::Model, cx);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "a/same");
        composer
            .search
            .update(cx, |search, cx| search.set_text("same", cx));
        let rows = composer.visible_choices(Category::Model, cx);
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["a/same", "b/same"]
        );
        composer
            .search
            .update(cx, |search, cx| search.set_text("b/", cx));
        assert_eq!(
            composer.visible_choices(Category::Model, cx)[0].id,
            "b/same"
        );
    });
}

#[gpui::test]
fn favorites_and_pools_are_groups_without_losing_exact_routes(cx: &mut TestAppContext) {
    let composer = cx.new(Composer::new);
    composer.update(cx, |composer, cx| {
        let pool = ModelChoice {
            id: "pool-id/alias-id".into(),
            label: "Research / Fast".into(),
            notice: None,
            efforts: vec![],
            selection: Some(ModelSelection::PoolAlias {
                pool_id: "pool-id".into(),
                alias_id: "alias-id".into(),
                revision: 7,
            }),
        };
        composer.state.models = Some(vec![model("a", "same"), model("b", "same"), pool]);
        composer.favorite_models = vec!["b/same".into(), "Pools/pool-id/alias-id".into()];
        composer.model_provider = Some("Favorites".into());
        assert_eq!(composer.model_groups(), ["Favorites", "a", "b", "Pools"]);
        let rows = composer.visible_choices(Category::Model, cx);
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["b/same", "Pools/pool-id/alias-id"]
        );
        composer.model_provider = Some("Pools".into());
        let rows = composer.visible_choices(Category::Model, cx);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "Pools/pool-id/alias-id");
        assert_eq!(
            composer.state.models.as_ref().unwrap()[2].selection,
            Some(ModelSelection::PoolAlias {
                pool_id: "pool-id".into(),
                alias_id: "alias-id".into(),
                revision: 7,
            })
        );
    });
}

#[gpui::test]
fn catalogs_are_not_cut_off_after_ten_models(cx: &mut TestAppContext) {
    let composer = cx.new(Composer::new);
    composer.update(cx, |composer, cx| {
        composer.state.models = Some(
            (0..25)
                .map(|index| model("a", &index.to_string()))
                .collect(),
        );
        assert_eq!(composer.visible_choices(Category::Model, cx).len(), 25);
    });
}

#[gpui::test]
fn direct_escape_restores_typing_without_changing_the_draft(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
    composer.update_in(cx, |composer, window, cx| {
        composer.set_text("draft", cx);
        composer
            .input
            .update(cx, |input, cx| input.select_all_text(cx));
        for category in [Category::Agent, Category::Effort, Category::Model] {
            composer.choose_category(category, window, cx);
            assert!(composer.search.read(cx).focus_handle(cx).is_focused(window));
            assert!(composer.escape(window, cx));
            assert!(composer.menu.is_none());
            assert!(composer.input.read(cx).focus_handle(cx).is_focused(window));
            assert_eq!(composer.text(cx), "draft");
            composer.input.update(cx, |input, cx| {
                assert_eq!(
                    input.selected_text_range(false, window, cx).unwrap().range,
                    0..5
                );
            });
        }
    });
}

#[gpui::test]
fn pointer_opening_keeps_category_menu_ownership_after_direct_opening(cx: &mut TestAppContext) {
    let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
    composer.update_in(cx, |composer, window, cx| {
        composer.choose_category(Category::Agent, window, cx);
        composer.dismiss_menu(cx);
        composer.toggle(Menu::Runtime(None), cx);
        composer.open_category(Category::Model, window, cx);
        assert!(composer.escape(window, cx));
        assert!(composer.menu == Some(Menu::Runtime(None)));
    });
}

#[gpui::test]
fn model_category_uses_catalog_display_names(cx: &mut TestAppContext) {
    let composer = cx.new(Composer::new);
    composer.update(cx, |composer, _| {
        composer.state.runtime.provider = "opencode-zen".into();
        composer.state.runtime.model = Some(Choice {
            id: "deepseek".into(),
            label: "deepseek".into(),
        });
        assert_eq!(composer.category_value(Category::Model), "Choose a model");
        let mut entry = model("opencode-zen", "deepseek");
        entry.label = "DeepSeek V4.1 Flash".into();
        composer.state.models = Some(vec![entry]);
        assert_eq!(
            composer.category_value(Category::Model),
            "OpenCode Zen/DeepSeek V4.1 Flash"
        );
    });
}

#[test]
fn the_pill_leaves_out_an_effort_that_says_nothing() {
    let choice = |label: &str| Choice {
        id: label.to_lowercase(),
        label: label.into(),
    };
    let mut view = RuntimeView {
        agent: Some(choice("Kanto")),
        provider: "openai".into(),
        model: Some(choice("gpt-5")),
        effort: Some(choice("Default")),
    };
    assert_eq!(
        pill_parts(&view, false),
        [Some("Kanto".into()), Some("gpt-5".into()), None]
    );
    view.effort = Some(choice("Unavailable"));
    assert_eq!(pill_parts(&view, false)[2], None);
    view.effort = Some(choice("High"));
    assert_eq!(
        pill_parts(&view, true),
        [
            Some("Kanto".into()),
            Some("OpenAI/gpt-5".into()),
            Some("High".into())
        ]
    );
}
