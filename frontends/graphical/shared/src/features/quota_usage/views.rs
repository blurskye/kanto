use super::*;
use kanto_contracts::providers::quota::{Status, SubjectSnapshot};
use kanto_frontend_shared::presentation::usage::{attempt_outcomes, measured, money};
/// A unix time shown in UTC, for readings that carry no query offset.
fn utc_time(unix: i64) -> String {
    format!("{} UTC", local_datetime(unix, 0))
}
fn optional(s: String) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}
#[component]
pub(super) fn Toolbar(mut state: Signal<State>, pending: bool) -> Element {
    let query = state.read().query.clone();
    let offset = query.as_ref().map_or(0, |q| q.utc_offset_minutes);
    rsx! {
        div { class: "quota-toolbar",
            label { "Range", select { "aria-label": "Usage time range", value: "custom",
                onchange: move |e| { let days=match e.value().as_str(){"1"=>1,"7"=>7,"30"=>30,_=>return};
                    let until=crate::platform::clock::now_seconds(); update_query(state,|q|{q.from=until-days*86400;q.until=until;}); },
                option { value: "1", "{kanto_frontend_shared::presentation::usage::range_label(1)}" } option { value: "7", "{kanto_frontend_shared::presentation::usage::range_label(7)}" } option { value: "30", "{kanto_frontend_shared::presentation::usage::range_label(30)}" } option { value: "custom", "Custom range" }
            } }
            if let Some(q)=query {
                label { "From", input { r#type: "datetime-local", step: "1", value: local_input_value(q.from, offset), onchange: move |e| if let Some(v)=parse_local_datetime(&e.value(), offset){update_query(state,|q|q.from=v)} } }
                label { "Until", input { r#type: "datetime-local", step: "1", value: local_input_value(q.until, offset), onchange: move |e| if let Some(v)=parse_local_datetime(&e.value(), offset){update_query(state,|q|q.until=v)} } }
                label { "Granularity", select { value: if q.granularity==Granularity::Hour{"hour"}else{"day"}, onchange: move |e|update_query(state,|q|q.granularity=if e.value()=="hour"{Granularity::Hour}else{Granularity::Day}), option { value: "hour", "Hourly" } option { value: "day", "Daily" } } }
                label { "UTC offset (minutes)", input { r#type: "number", min: "-840", max: "840", value: "{q.utc_offset_minutes}", onchange: move |e|if let Ok(v)=e.value().parse::<i32>(){update_query(state,|q|q.utc_offset_minutes=v)} } }
                label { "Search labels/model", input { value: q.search, onchange: move |e|update_query(state,|q|q.search=e.value()) } }
                details { class: "quota-filters", summary { "Filters" }
                    label { "Provider ID", input { value: q.provider_id.clone().unwrap_or_default(), onchange: move |e|update_query(state,|q|q.provider_id=optional(e.value())) } }
                    label { "Account ID", input { value: q.account_id.clone().unwrap_or_default(), onchange: move |e|update_query(state,|q|q.account_id=optional(e.value())) } }
                    label { "Pool ID", input { value: q.pool_id.clone().unwrap_or_default(), onchange: move |e|update_query(state,|q|q.pool_id=optional(e.value())) } }
                    label { "Alias ID", input { value: q.alias_id.clone().unwrap_or_default(), onchange: move |e|update_query(state,|q|q.alias_id=optional(e.value())) } }
                    label { "Actual model", input { value: q.model_id.clone().unwrap_or_default(), onchange: move |e|update_query(state,|q|q.model_id=optional(e.value())) } }
                    label { "Project ID", input { value: q.project_id.clone().unwrap_or_default(), onchange: move |e|update_query(state,|q|q.project_id=optional(e.value())) } }
                    label { "Agent ID", input { value: q.agent_id.clone().unwrap_or_default(), onchange: move |e|update_query(state,|q|q.agent_id=optional(e.value())) } }
                    label { "Operation kind", input { value: q.operation.clone().unwrap_or_default(), onchange: move |e|update_query(state,|q|q.operation=optional(e.value())) } }
                    label { "Origin", select { value: q.origin.map(|v|format!("{v:?}")).unwrap_or_default(), onchange: move |e|update_query(state,|q|q.origin=match e.value().as_str(){"Chat"=>Some(Origin::Chat),"Worker"=>Some(Origin::Worker),"Schedule"=>Some(Origin::Schedule),"Tool"=>Some(Origin::Tool),"Compaction"=>Some(Origin::Compaction),"Other"=>Some(Origin::Other),_=>None}),
                        option { value: "", "All origins" } for value in ["Chat","Worker","Schedule","Tool","Compaction","Other"] { option { value, "{value}" } }
                    } }
                    label { "Outcome", select { value: q.outcome.map(|v|format!("{v:?}")).unwrap_or_default(), onchange: move |e|update_query(state,|q|q.outcome=match e.value().as_str(){"Succeeded"=>Some(Outcome::Succeeded),"Rejected"=>Some(Outcome::Rejected),"Failed"=>Some(Outcome::Failed),"Cancelled"=>Some(Outcome::Cancelled),"Unknown"=>Some(Outcome::Unknown),"Pending"=>Some(Outcome::Pending),_=>None}),
                        option { value: "", "All outcomes" } for value in ["Succeeded","Rejected","Failed","Cancelled","Unknown","Pending"] { option { value, "{value}" } }
                    } }
                }
            }
            label { "Trend metric", select { onchange: move |e|state.write().metric=match e.value().as_str(){"attempts"=>Metric::Attempts,"tokens"=>Metric::Tokens,"errors"=>Metric::Errors,"latency"=>Metric::Latency,"first"=>Metric::FirstToken,_=>Metric::Logical},
                option { value: "logical", "Requests" } option { value: "attempts", "Attempts" } option { value: "tokens", "Reported tokens" } option { value: "errors", "Failed / rejected attempts" } option { value: "latency", "p95 duration" } option { value: "first", "p95 first-token time" }
            } }
            label { class: "quota-check", input { r#type: "checkbox", checked: state.read().compare, onchange: move |e|state.with_mut(|s|{s.compare=e.checked();s.generation=Edit::default();}) } "Compare previous period" }
            button { r#type: "button", disabled: pending, onclick: move |_|state.with_mut(|s|{s.refresh=Edit::default();s.generation=Edit::default();}), "Refresh" }
            p { class: "quota-note", "Times use the UTC offset above." }
        }
    }
}
#[component]
pub(super) fn Summary(statistics: Statistics) -> Element {
    rsx! { dl { class: "quota-summary",
        div { dt { "Requests" } dd { "{statistics.logical_requests}" } }
        div { dt { "Attempts" } dd { "{statistics.physical_attempts}" } }
        div { dt { "Provider-reported tokens" } dd { {measured(&statistics.total_tokens)} } }
        div { dt { "Attempt outcomes" } dd { {attempt_outcomes(&statistics)} } }
        div { dt { "Failovers" } dd { "{statistics.failovers}" } }
        div { dt { "Costs by source" } dd { if statistics.costs.is_empty() { "Unknown" } else { for c in &statistics.costs { p { {money(c)} } } } } }
    } }
}
/// Show each shared allowance once, newest first; unknown subjects stay account-scoped.
pub(super) fn deduplicate_quota(mut snapshots: Vec<SubjectSnapshot>) -> Vec<SubjectSnapshot> {
    snapshots.sort_by_key(|q| std::cmp::Reverse((q.observed_at, q.revision)));
    let mut seen = std::collections::BTreeSet::new();
    snapshots.retain(|q| {
        seen.insert((
            q.provider_id.clone(),
            q.verified_subject.is_some(),
            q.verified_subject
                .clone()
                .unwrap_or_else(|| q.account_id.clone()),
        ))
    });
    snapshots
}

#[component]
pub(super) fn Capacity(accounts: Vec<AccountUsage>) -> Element {
    let snapshots = deduplicate_quota(accounts.iter().filter_map(|a| a.quota.clone()).collect());
    rsx! { section { "aria-label": "Current provider-native capacity",
        h3 { "Current capacity" }
        p { class: "quota-note", "Each shared allowance appears once." }
        if snapshots.is_empty() { p { "No current readings yet. Open an account on the Accounts tab to see its last reading." } }
        for q in snapshots { Quota { snapshot:q } }
        if accounts.is_empty() { p { "No accounts to show." } }
    } }
}
#[component]
fn Quota(snapshot: SubjectSnapshot) -> Element {
    let fresh = crate::platform::clock::now_seconds() < snapshot.fresh_until
        && crate::platform::clock::now_seconds() >= snapshot.observed_at;
    rsx! { article { class: "quota-subject",
        h4 { "{snapshot.provider_id} / {snapshot.account_id}" }
        p { "Usage: " {match snapshot.ordinary_usage_allowed { Some(true)=>"Confirmed allowed",Some(false)=>"Confirmed blocked",None=>"Unknown" }} " · " if fresh { "Fresh" } else { "Old reading" } }
        p { class: "quota-note", "Source {snapshot.source} · observed " {utc_time(snapshot.observed_at)} " · Shared allowance: " {snapshot.verified_subject.as_deref().unwrap_or("not known")} }
        for m in snapshot.windows {
            div { class: "quota-window", p { "{m.window.label} · {m.unit} · {m.semantics}" }
                if let Some(percent)=m.window.used_percent.filter(|v|v.is_finite() && *v>=0.0 && *v<=100.0) {
                    progress { max: "100", value: "{percent}", "aria-label": format!("{} used {} percent",m.window.label,percent) }
                    span { " {percent:.2}% used" }
                }
                p { "Remaining " {m.window.remaining.map(|v|v.to_string()).unwrap_or_else(||"Unknown".into())} " / limit " {m.window.limit.map(|v|v.to_string()).unwrap_or_else(||"Unknown".into())} " · reset " {m.window.reset_at.as_deref().unwrap_or("Unknown")} }
            }
        }
        p { "Resets available: " {snapshot.available_reset_count.map(|v|v.to_string()).unwrap_or_else(||"Unknown".into())} }
        if let Some(benefits)=snapshot.benefits {
            for benefit in benefits { p { "Benefit {benefit.id} · " if benefit.available { "Available" } else { "Unavailable or unknown" } " · expiry " {benefit.expires_at.map(utc_time).unwrap_or_else(||"Not reported / no expiry".into())} } }
        }
    } }
}
#[component]
pub(super) fn Accounts(
    app: Signal<AppState>,
    mut state: Signal<State>,
    accounts: Vec<AccountUsage>,
) -> Element {
    let selected = state.read().account.clone();
    let search = state
        .read()
        .query
        .as_ref()
        .map(|q| q.search.to_lowercase())
        .unwrap_or_default();
    let filter_provider = state
        .read()
        .query
        .as_ref()
        .and_then(|q| q.provider_id.clone());
    let filtered: Vec<_> = accounts
        .iter()
        .filter(|a| {
            (search.is_empty()
                || a.label.to_lowercase().contains(&search)
                || a.provider_id.contains(&search))
                && filter_provider.as_ref().is_none_or(|p| *p == a.provider_id)
        })
        .collect();
    rsx! { div { class: "quota-account-layout",
        nav { "aria-label": "Provider accounts",
            if filtered.is_empty() { p { "No matching visible accounts." } }
            for a in filtered {
                button { r#type: "button", class: "quota-account-row", "aria-pressed": selected.as_ref()==Some(&a.account_id),
                    onclick: { let id=a.account_id.clone(); move |_|state.write().account=Some(id.clone()) },
                    strong { "{a.label}" } span { "{a.provider_id} · " if a.enabled { "Enabled" } else { "Paused" } }
                }
            }
        }
        if let Some(a)=accounts.iter().find(|a|Some(&a.account_id)==selected.as_ref()) {
            article { class: "quota-account-detail",
                button { r#type:"button",onclick:move |_|state.write().account=None,"Back to accounts" }
                h3 { "{a.label}" } p { "{a.provider_id} · Account {a.account_id} · Plan " {a.plan.as_deref().unwrap_or("Unknown")} }
                if !a.enabled { p { "Paused" } }
                if let Some(q)=&a.quota { Quota { snapshot:q.clone() } }
                else if let Some(cached)=&a.cached_usage {
                    p { class:"quota-note", "Last reading " {utc_time(cached.cached_at)} ". Shared allowance and eligibility are unknown." }
                    match &cached.usage.subscription_quota {
                        Status::Available(q)=>rsx!{for window in &q.windows { p { "{window.label} · " {format!("{:?}",window.kind)} " · used " {window.used_percent.map(|v|format!("{v:.2}%")).unwrap_or_else(||"Unknown".into())} " · reset " {window.reset_at.as_deref().unwrap_or("Unknown")} } }},
                        Status::Unavailable=>rsx!{p{"Subscription allowance is not available for this account."}},
                    }
                    match &cached.usage.payg {
                        kanto_contracts::providers::payg::Status::Available(p)=>rsx!{for balance in &p.balances { p { "{balance.label}: {balance.available} {balance.currency} (money balance, not resets)" } }},
                        _=>rsx!{p{"Pay-as-you-go balance is not available."}},
                    }
                } else { p { "No details yet. Unknown is not zero." } }
                if let Some(quantity)=a.unpriced_credit_quantity { p { "Provider credit: {quantity}" } }
                h4 { "Resets and automation" }
                match &a.reset_support {
                    ResetSupport::Unavailable { reason, evidence } => rsx! { p { "{reason}" } if let Some(evidence) = evidence { a { href: evidence.clone(), "Protocol evidence" } } p { "Banked resets are not available for this provider." } },
                    ResetSupport::Supported { protocol } => rsx! { p { "Protocol {protocol}." } ResetControls { app, state, account: a.clone() } },
                }
                button { r#type:"button",onclick:{let id=a.account_id.clone();move |_|{update_query(state,|q|q.account_id=Some(id.clone()));state.write().tab=Tab::Reports;}},"Show usage trends" }
                button { r#type:"button",onclick:{let id=a.account_id.clone();move |_|{update_query(state,|q|q.account_id=Some(id.clone()));state.write().tab=Tab::Requests;}},"Show requests" }
                p { class:"quota-note","Edit accounts in Providers & accounts." }
            }
        } else { p { "Choose an account to see its quota, resets and requests." } }
    } }
}
#[component]
fn ResetControls(
    app: Signal<AppState>,
    mut state: Signal<State>,
    account: AccountUsage,
) -> Element {
    let now = crate::platform::clock::now_seconds();
    let busy = state.read().reset_busy;
    let message = state.read().reset_message.clone();
    let ready = reset_ready(&account, now);
    let check = account
        .latest_reset
        .as_ref()
        .filter(|r| matches!(r.state, ResetState::CheckingOutcome | ResetState::Confirmed))
        .map(|r| r.operation_id.clone());
    rsx! {
        p { class: "quota-note", "Each reset can be used once. Use it when the allowance runs out." }
        div { class: "quota-actions",
            button { r#type: "button", disabled: busy || !account.enabled, onclick: { let account = account.clone(); move |_| check_allowance(app, state, account.clone()) }, "Check allowance" }
            button { r#type: "button", disabled: busy || !ready, onclick: { let account = account.clone(); move |_| use_reset(app, state, account.clone()) }, "Use a reset" }
            if let Some(operation_id) = check {
                button { r#type: "button", disabled: busy, onclick: move |_| check_outcome(app, state, operation_id.clone()), "Check outcome" }
            }
        }
        if let Some(latest) = &account.latest_reset { p { role: "status", "Last reset: " {reset_label(latest.state)} } }
        if let Some(message) = message { p { role: "status", "{message}" } }
    }
}
#[component]
pub(super) fn Reports(
    mut state: Signal<State>,
    report: UsageReport,
    comparison: Option<UsageReport>,
) -> Element {
    rsx! {
        if report.collection_started_at.is_some() { Summary { statistics:report.summary.clone() } }
        else { p { "No usage recorded for this range." } }
        if let Some(comparison)=comparison { h3 { "Previous period" } if comparison.collection_started_at.is_some() { Summary { statistics:comparison.summary } } else { p { "No data for the previous period." } } }
        super::charts::CostTrends { report:report.clone() }
        div { class:"quota-table-scroll", table { caption { "Totals by hour or day. Gaps are left out." }
            thead { tr { for label in ["Time","Requests","Attempts","Input","Output","Cache read","Cache write","Reasoning","Total","Duration p50/p95 (ms)","First token p50/p95 (ms)","Costs"] { th{scope:"col","{label}"} } } }
            tbody { for bucket in &report.buckets { tr {
                th{scope:"row",{local_datetime(bucket.starts_at, report.query.utc_offset_minutes)}}td{"{bucket.statistics.logical_requests}"}td{"{bucket.statistics.physical_attempts}"}
                for m in [&bucket.statistics.input,&bucket.statistics.output,&bucket.statistics.cached_input,&bucket.statistics.cache_write,&bucket.statistics.reasoning,&bucket.statistics.total_tokens] { td { tabindex:"0",{measured(m)} } }
                td{ {format!("{:?}/{:?} ({} reported)",bucket.statistics.duration_p50_ms,bucket.statistics.duration_p95_ms,bucket.statistics.duration_reported)} }
                td{ {format!("{:?}/{:?} ({} reported)",bucket.statistics.first_token_p50_ms,bucket.statistics.first_token_p95_ms,bucket.statistics.first_token_reported)} }
                td{ if bucket.statistics.costs.is_empty(){"Unknown"}else{for c in &bucket.statistics.costs{p{{money(c)}}}} }
            } } }
        } }
        details { summary { "Breakdowns by account, provider, model and more" }
            div { class:"quota-table-scroll", table {
                caption { "Request counts exclude SDK session turns; their tokens and costs are included. One request can use several accounts." }
                thead { tr { th{scope:"col","Dimension"}th{scope:"col","Identity"}th{scope:"col","Requests / attempts"}th{scope:"col","Reported tokens"}th{scope:"col","Costs"} } }
                tbody { for b in &report.breakdowns { tr { td{{format!("{:?}",b.kind)}}th{scope:"row","{b.id}"}td{"{b.statistics.logical_requests} / {b.statistics.physical_attempts}"}td{{measured(&b.statistics.total_tokens)}}td{for c in &b.statistics.costs{p{{money(c)}}}} } } }
            } }
        }
        div { class:"quota-actions",
            button { r#type:"button",onclick:{let report=report.clone();move |_|state.write().export=kanto_client::providers::usage_reporting::export::json(&report).ok()},"Prepare JSON export" }
            button { r#type:"button",onclick:{let report=report.clone();move |_|state.write().export=Some(kanto_client::providers::usage_reporting::export::csv(&report))},"Prepare CSV export" }
        }
        if let Some(content)=state.read().export.clone(){
            crate::components::shared::copy_button::CopyButton { content:content.clone(),label:"Copy report",copied_label:"Report copied" }
            details { summary { "Export preview (selectable)" } pre { class:"quota-export","{content}" } }
        }
        p { class:"quota-note","Exports use the same filters. Prompts and credentials are left out." }
    }
}
#[component]
pub(super) fn Requests(mut state: Signal<State>, page: RequestPage, pending: bool) -> Element {
    rsx! { section { "aria-label":"Logical request history", h3 { "Requests" }
        if page.requests.is_empty() { p { "No requests in this range." } }
        for request in page.requests {
            details { class:"quota-request", summary {
                if request.attempts.first().is_some_and(|a| a.is_sdk_session()) {
                    "{request.id} · SDK session turn"
                } else {
                    "{request.id} · {request.attempts.len()} attempts"
                }
            }
                for a in request.attempts {
                    article { p { {utc_time(a.started_at)} " · {a.route.provider_id} / {a.route.account_label} / {a.route.model_id} · " {format!("{:?}",a.outcome)} }
                        p { "Pool " {a.route.pool_id.as_deref().unwrap_or("Direct exact pin")} " · alias " {a.route.alias_id.as_deref().unwrap_or("None")} " · operation {a.operation} · origin " {format!("{:?}",a.origin)} }
                        p { "Duration " {a.duration_ms.map(|v|format!("{v} ms")).unwrap_or_else(||"Unknown".into())} " · TTFT " {a.first_token_ms.map(|v|format!("{v} ms")).unwrap_or_else(||"Unknown".into())} " · output throughput " {a.generation_ms.filter(|v|*v>0).zip(a.tokens.output).map(|(ms,t)|format!("{:.2} provider tokens/s",t as f64*1000.0/ms as f64)).unwrap_or_else(||"Unknown".into())} }
                        p { "Requested tier " {a.route.requested_tier.as_deref().unwrap_or("Unknown/default")} " · observed tier " {a.route.observed_tier.as_deref().unwrap_or("Unknown")} }
                        p { "Input " {a.tokens.input.map(|v|v.to_string()).unwrap_or_else(||"Unknown".into())} " · output " {a.tokens.output.map(|v|v.to_string()).unwrap_or_else(||"Unknown".into())} " · cache read " {a.tokens.cached_input.map(|v|v.to_string()).unwrap_or_else(||"Unknown".into())} " · cache write " {a.tokens.cache_write.map(|v|v.to_string()).unwrap_or_else(||"Unknown".into())} " · reasoning " {a.tokens.reasoning.map(|v|v.to_string()).unwrap_or_else(||"Unknown".into())} }
                        p { "Source {a.tokens.source} · version {a.revision} · updated " {utc_time(a.observed_at)} }
                        for c in a.costs { p { "{c.currency} " {format!("{:.6} · {:?}",c.millionths as f64/1_000_000.0,c.basis)} " · source {c.source} · price " {c.price_version.as_deref().unwrap_or("Provider bill / unknown price")} } }
                        if let Some(reason)=a.failover_reason{p{"Routing explanation: {reason}"}}
                        if let Some(run)=a.run_id{p{"Run {run}."}}
                    }
                }
            }
        }
        div { class:"quota-actions",
            button { r#type:"button",disabled:pending||state.read().cursors.is_empty(),onclick:move |_|state.with_mut(|s|{if let Some(cursor)=s.cursors.pop(){if let Some(q)=s.query.as_mut(){q.cursor=cursor;s.generation=Edit::default();}}}),"Previous page" }
            button { r#type:"button",disabled:pending||page.next.is_none(),onclick:{let next=page.next.clone();move |_|state.with_mut(|s|{if let Some(q)=s.query.as_mut(){s.cursors.push(q.cursor.clone());q.cursor=next.clone();s.generation=Edit::default();}})},"Next page" }
        }
    } }
}
