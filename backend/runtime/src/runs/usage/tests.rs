use super::*;

#[tokio::test]
async fn unknown_costs_stay_unknown_after_later_priced_turns() {
    let fixture = crate::storage::db::test_support::Fixture::sqlite().await;
    repo::submissions::fixture::insert_agent_run(&fixture.database, "usage-run", 1, "{}")
        .await
        .unwrap();
    for price in [Some(1.0), None, Some(2.0)] {
        let pricing = ModelPricing {
            input: price,
            output: price,
            cache_read: price,
            cache_write: price,
            ..Default::default()
        };
        persist_context_usage(
            &fixture.database,
            "usage-run",
            "fixture",
            "model",
            3_000_000,
            1_000_000,
            1_000_000,
            1_000_000,
            None,
            &pricing,
        )
        .await
        .unwrap();
    }
    let usage = load_chat_context_usage(&fixture.database, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(usage.input_cost, None);
    assert_eq!(usage.output_cost, None);
    assert_eq!(usage.cache_read_cost, None);
    assert_eq!(usage.cache_write_cost, None);
}

#[test]
fn calculates_per_million_token_cost() {
    assert_eq!(token_cost(250_000, Some(2.0)), Some(0.5));
    assert_eq!(token_cost(0, None), Some(0.0));
    assert_eq!(token_cost(1, None), None);
}
