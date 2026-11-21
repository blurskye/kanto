use super::*;
use crate::storage::db::queries::providers::usage_reporting::tests::{attempt, query};
#[test]
fn logical_vs_attempts_subsets_unknown_coverage_currencies_and_cost_bases() {
    let mut a = attempt("a", "logical", "account-a");
    a.outcome = Outcome::Succeeded;
    a.tokens = Tokens {
        input: Some(100),
        output: Some(20),
        cached_input: Some(50),
        reasoning: Some(8),
        cached_input_semantics: Subset::Included,
        reasoning_semantics: Subset::Included,
        ..Tokens::default()
    };
    a.duration_ms = Some(25);
    a.first_token_ms = Some(4);
    a.costs = vec![Cost {
        millionths: 100,
        currency: "USD".into(),
        basis: CostBasis::ProviderBilled,
        source: "provider".into(),
        price_version: None,
        priced_at: None,
    }];
    let mut b = attempt("b", "logical", "account-b");
    b.outcome = Outcome::Unknown;
    b.failover_reason = Some("confirmed_rejection".into());
    b.costs = vec![Cost {
        millionths: 200,
        currency: "EUR".into(),
        basis: CostBasis::EstimatedApi,
        source: "price".into(),
        price_version: Some("v1".into()),
        priced_at: Some(100),
    }];
    let s = statistics(&[&a, &b]);
    assert_eq!(s.logical_requests, 1);
    assert_eq!(s.physical_attempts, 2);
    assert_eq!(s.total_tokens.value, Some(120));
    assert_eq!(s.total_tokens.reported, 1);
    assert_eq!(s.total_tokens.attempts, 2);
    assert_eq!(s.cached_input.value, Some(50));
    assert_eq!(s.costs.len(), 2);
    assert_eq!(s.duration_p95_ms, Some(25));
    assert_eq!(s.duration_reported, 1);
    assert_eq!(s.unknown, 1);
    a.tokens.cached_input_semantics = Subset::Unknown;
    assert_eq!(total(&a.tokens), None);
    a.tokens.total = Some(120);
    assert_eq!(total(&a.tokens), Some(120));
}
#[test]
fn absent_measurements_and_unobserved_buckets_are_gaps_not_zero() {
    let a = attempt("a", "logical", "account-a");
    let report = report(query(), &[a], 1000, Some(100), false);
    assert_eq!(report.buckets.len(), 1);
    assert_eq!(report.summary.total_tokens.value, None);
    assert!(report.summary.costs.is_empty());
    let empty = report.query.clone();
    let report = super::report(empty, &[], 1000, None, false);
    assert!(report.buckets.is_empty());
    assert_eq!(report.collection_started_at, None);
}
#[test]
fn cost_bases_never_sum_subscription_equivalent_into_money_spent() {
    let mut a = attempt("a", "logical", "account-a");
    a.costs = vec![
        Cost {
            millionths: 10,
            currency: "USD".into(),
            basis: CostBasis::ProviderBilled,
            source: "bill".into(),
            price_version: None,
            priced_at: None,
        },
        Cost {
            millionths: 30,
            currency: "USD".into(),
            basis: CostBasis::SubscriptionApiEquivalent,
            source: "price".into(),
            price_version: Some("v1".into()),
            priced_at: Some(100),
        },
    ];
    assert_eq!(statistics(&[&a]).costs.len(), 2);
}
