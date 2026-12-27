//! What AI usage really cost, per project and per client.
//!
//! Usage covered by a recorded subscription (same provider, inside the paid
//! period) costs its share of that payment. All other usage costs its API
//! price. Nothing is counted both ways. Invoices and the cost report share
//! these functions so they always agree.

use crate::config::Config;
use crate::invoice::{convert_between, to_currency};
use crate::next_day;
use devmeter_core::allocation::{AllocationMethod, allocate, weighted_share};
use devmeter_core::exact_to_minor;
use devmeter_db::{CostFilter, Ledger, SubscriptionRow};
use std::collections::BTreeMap;

/// One project's part of a subscription. `project_id: None` is usage not
/// assigned to any project: it keeps its own share so clients never pay it.
#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub project_id: Option<String>,
    /// Part of the payment, in the subscription's currency.
    pub allocation_minor: i64,
    /// The usage behind it over the whole subscription period.
    pub usage_exact: i64,
}

/// Provider whose usage a subscription pays for. Subscriptions for tools
/// DevMeter does not collect from (e.g. Cursor) return `None` and are spread
/// over all usage as an extra cost.
fn covered_provider(ledger: &Ledger, sub: &SubscriptionRow) -> anyhow::Result<Option<String>> {
    Ok(ledger
        .provider_known(&sub.provider)?
        .then(|| sub.provider.clone()))
}

fn sub_window(sub: &SubscriptionRow) -> (String, String) {
    (
        format!("{}T00:00:00Z", sub.period_start),
        next_day(&sub.period_end),
    )
}

/// Split a subscription payment. Shares sum exactly to the payment, or the
/// result is empty when there was no usage to split it by.
pub fn split_subscription(ledger: &Ledger, sub: &SubscriptionRow) -> anyhow::Result<Vec<Share>> {
    let provider = covered_provider(ledger, sub)?;
    let (from, to) = sub_window(sub);
    let filter = CostFilter {
        provider: provider.as_deref(),
        from: &from,
        to: &to,
        ..Default::default()
    };
    let method =
        AllocationMethod::parse(&sub.allocation_method).unwrap_or(AllocationMethod::UsageWeighted);
    let mut unassigned = ledger.exact_cost(&filter)?;
    let mut used: Vec<(Option<String>, i64)> = Vec::new();
    for p in ledger.list_projects()? {
        let usage = ledger.exact_cost(&CostFilter {
            project_id: Some(&p.id),
            ..filter
        })?;
        unassigned -= usage;
        if usage > 0 {
            used.push((Some(p.id), usage));
        }
    }
    if unassigned > 0 && method == AllocationMethod::UsageWeighted {
        used.push((None, unassigned));
    }
    if used.is_empty() {
        return Ok(vec![]);
    }
    let weights: Vec<i64> = used.iter().map(|u| u.1).collect();
    let parts = allocate(sub.amount_minor, &weights, method)?;
    Ok(used
        .into_iter()
        .zip(parts)
        .map(|((project_id, usage_exact), allocation_minor)| Share {
            project_id,
            allocation_minor,
            usage_exact,
        })
        .collect())
}

/// The part of `share` that belongs to usage inside `[from, to)`.
pub fn share_in_window(
    ledger: &Ledger,
    sub: &SubscriptionRow,
    share: &Share,
    from: &str,
    to: &str,
    unbilled_only: bool,
) -> anyhow::Result<i64> {
    let provider = covered_provider(ledger, sub)?;
    let (sub_from, sub_to) = sub_window(sub);
    let projects = ledger.list_projects()?;
    let mut filter = CostFilter {
        project_id: share.project_id.as_deref(),
        provider: provider.as_deref(),
        from: from.max(&sub_from),
        to: to.min(&sub_to),
        unbilled_only,
        uncovered_only: false,
    };
    let mut usage = ledger.exact_cost(&filter)?;
    if share.project_id.is_none() {
        for p in &projects {
            filter.project_id = Some(&p.id);
            usage -= ledger.exact_cost(&filter)?;
        }
    }
    Ok(weighted_share(
        share.allocation_minor,
        usage,
        share.usage_exact,
    ))
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct ClientCost {
    pub client: String,
    /// Share of subscription payments.
    pub subscription_minor: i64,
    /// API price of usage no subscription covers.
    pub api_minor: i64,
    pub total_minor: i64,
    /// What all of the client's usage would have cost at API prices.
    pub api_value_minor: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CostReport {
    pub currency: String,
    pub clients: Vec<ClientCost>,
    /// Subscriptions that are left out or could not be matched to usage.
    pub notes: Vec<String>,
}

const UNASSIGNED: &str = "(unassigned usage)";

/// Cost per client for usage inside `[from, to)`, in the default currency.
pub fn cost_per_client(
    ledger: &Ledger,
    cfg: &Config,
    from: &str,
    to: &str,
) -> anyhow::Result<CostReport> {
    let currency = cfg.default_currency.clone();
    let names: BTreeMap<String, String> = ledger
        .list_clients()?
        .into_iter()
        .map(|c| (c.id, c.name))
        .collect();
    let owner: BTreeMap<String, String> = ledger
        .list_projects()?
        .into_iter()
        .map(|p| {
            let name = p.client_id.and_then(|c| names.get(&c).cloned());
            let fallback = if p.is_internal {
                "(internal)"
            } else {
                "(no client)"
            };
            (p.id, name.unwrap_or_else(|| fallback.into()))
        })
        .collect();

    // Exact USD usage per client: (not covered by a subscription, all).
    let mut usage: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    let all = CostFilter {
        from,
        to,
        ..Default::default()
    };
    let uncovered = CostFilter {
        uncovered_only: true,
        ..all
    };
    let mut rest = (ledger.exact_cost(&uncovered)?, ledger.exact_cost(&all)?);
    for (pid, client) in &owner {
        let project_id = Some(pid.as_str());
        let u = ledger.exact_cost(&CostFilter {
            project_id,
            ..uncovered
        })?;
        let a = ledger.exact_cost(&CostFilter { project_id, ..all })?;
        rest = (rest.0 - u, rest.1 - a);
        let e = usage.entry(client.clone()).or_default();
        *e = (e.0 + u, e.1 + a);
    }
    usage.insert(UNASSIGNED.into(), rest);

    let mut subscription: BTreeMap<String, i64> = BTreeMap::new();
    let mut notes = Vec::new();
    for sub in ledger.list_subscriptions()? {
        let (sub_from, sub_to) = sub_window(&sub);
        if sub_to.as_str() <= from || sub_from.as_str() >= to {
            continue;
        }
        let shares = split_subscription(ledger, &sub)?;
        let label = format!(
            "{} {} {}",
            sub.provider,
            sub.plan_name,
            crate::money(sub.amount_minor, &sub.currency)
        );
        if shares.is_empty() {
            notes.push(format!("{label} is not included: no usage to split it by"));
        } else if covered_provider(ledger, &sub)?.is_none() {
            notes.push(format!(
                "{label} is split over all usage: nothing recorded from provider '{}'",
                sub.provider
            ));
        }
        let mut per_client: BTreeMap<&str, i64> = BTreeMap::new();
        for s in &shares {
            let client = s.project_id.as_ref().map_or(UNASSIGNED, |p| &owner[p]);
            *per_client.entry(client).or_default() +=
                share_in_window(ledger, &sub, s, from, to, false)?;
        }
        for (client, minor) in per_client {
            *subscription.entry(client.into()).or_default() +=
                convert_between(cfg, minor, &sub.currency, &currency);
        }
    }

    let mut clients: Vec<ClientCost> = usage
        .into_iter()
        .map(|(client, (uncovered, all))| {
            let subscription_minor = subscription.get(&client).copied().unwrap_or(0);
            let api_minor = to_currency(cfg, exact_to_minor(uncovered), &currency);
            ClientCost {
                subscription_minor,
                api_minor,
                total_minor: subscription_minor + api_minor,
                api_value_minor: to_currency(cfg, exact_to_minor(all), &currency),
                client,
            }
        })
        .filter(|c| c.total_minor != 0 || c.api_value_minor != 0)
        .collect();
    clients.sort_by_key(|c| std::cmp::Reverse(c.total_minor));
    Ok(CostReport {
        currency,
        clients,
        notes,
    })
}

/// `[from, to)` bounds of a "YYYY-MM" month.
pub fn month_window(month: &str) -> anyhow::Result<(String, String)> {
    let first = chrono::NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d")
        .map_err(|_| anyhow::anyhow!("invalid month: {month} (expected YYYY-MM)"))?;
    let next = first + chrono::Months::new(1);
    Ok((format!("{first}T00:00:00Z"), format!("{next}T00:00:00Z")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invoice::{Basis, InvoicePreview, finalize, preview, snapshot_json, to_invoice_row};
    use devmeter_core::{
        AccountingData, Attribution, EXACT_PER_MINOR, EventSource, EventTimestamps, ModelIdentity,
        SCHEMA_VERSION, TokenUsage, UsageEvent,
    };
    use devmeter_db::{InvoiceRow, new_id};

    const NOV: (&str, &str) = ("2026-11-01T00:00:00Z", "2026-12-01T00:00:00Z");

    struct Fixture {
        db: Ledger,
        cfg: Config,
    }

    impl Fixture {
        fn new() -> Self {
            let cfg = Config {
                default_currency: "USD".into(),
                ..Default::default()
            };
            Self {
                db: Ledger::open_in_memory().unwrap(),
                cfg,
            }
        }
        fn project(&self, client: &str) -> String {
            let c = self.db.upsert_client(client, None, "USD").unwrap();
            let path = format!("/work/{client}");
            self.db
                .upsert_project(&path, client, "USD", false, Some(&c.id))
                .unwrap()
                .id
        }
        /// One event costing `cents` on the given November day.
        fn usage(&self, project: Option<&str>, provider: &str, day: u32, cents: i64) {
            let id = new_id();
            let ev = UsageEvent {
                id: id.clone(),
                schema_version: SCHEMA_VERSION,
                source: EventSource {
                    agent: "test".into(),
                    source_id: id.clone(),
                    session_id: "s".into(),
                    message_id: Some(id),
                    source_file: "-".into(),
                    source_version: None,
                },
                attribution: Attribution {
                    project_id: project.map(str::to_string),
                    client_id: None,
                    confidence: "cwd".into(),
                },
                model: ModelIdentity {
                    provider: provider.into(),
                    model_id: format!("{provider}-model"),
                    display_name: None,
                },
                usage: TokenUsage::default(),
                accounting: AccountingData {
                    api_equivalent_minor: None,
                    currency: "USD".into(),
                    pricing_version: None,
                    confidence: "priced".into(),
                },
                timestamps: EventTimestamps {
                    occurred_at: format!("2026-11-{day:02}T10:00:00Z"),
                    collected_at: "2026-12-01T00:00:00Z".into(),
                },
            };
            self.db
                .insert_event(&ev, Some(cents * EXACT_PER_MINOR), None, None)
                .unwrap();
        }
        fn subscribe(&self, provider: &str, cents: i64) -> SubscriptionRow {
            let sub = SubscriptionRow {
                id: new_id(),
                provider: provider.into(),
                plan_name: "Plan".into(),
                amount_minor: cents,
                currency: "USD".into(),
                interval_label: "monthly".into(),
                payment_date: "2026-11-01".into(),
                period_start: "2026-11-01".into(),
                period_end: "2026-11-30".into(),
                tax_minor: 0,
                renewal_date: None,
                allocation_method: "usage_weighted".into(),
                created_at: "2026-11-01T00:00:00Z".into(),
            };
            self.db.add_subscription(&sub).unwrap();
            sub
        }
        fn preview(&self, project: &str, days: (u32, u32), basis: Basis) -> InvoicePreview {
            let from = format!("2026-11-{:02}T00:00:00Z", days.0);
            let to = next_day(&format!("2026-11-{:02}", days.1));
            preview(
                &self.db,
                &self.cfg,
                project,
                None,
                "USD",
                &from,
                &to,
                Some(0),
                None,
                basis,
            )
            .unwrap()
        }
        fn draft(&self, project: &str, days: (u32, u32)) -> InvoiceRow {
            let p = self.preview(project, days, Basis::Cost);
            let from = format!("2026-11-{:02}", days.0);
            let to = format!("2026-11-{:02}", days.1);
            let row = to_invoice_row(&self.db, &p, project, None, &from, &to, "DRAFT").unwrap();
            let snap = snapshot_json(&p, "p", None, "test");
            self.db.create_invoice(&row, &snap, &p.charges).unwrap();
            row
        }
        fn costs(&self) -> CostReport {
            cost_per_client(&self.db, &self.cfg, NOV.0, NOV.1).unwrap()
        }
        fn client(&self, name: &str) -> ClientCost {
            let r = self.costs();
            r.clients.into_iter().find(|c| c.client == name).unwrap()
        }
    }

    #[test]
    fn subscription_is_charged_once_across_invoices() {
        let f = Fixture::new();
        let (a, b) = (f.project("a"), f.project("b"));
        f.usage(Some(&a), "anthropic", 5, 1500);
        f.usage(Some(&a), "anthropic", 20, 1500);
        f.usage(Some(&b), "anthropic", 20, 7000);
        f.subscribe("anthropic", 20000); // a's share: 30% = $60
        let first = f.draft(&a, (1, 15));
        assert_eq!(first.total_minor, 3000);
        finalize(&f.db, &first).unwrap();
        let second = f.draft(&a, (16, 30));
        assert_eq!(second.total_minor, 3000);
        finalize(&f.db, &second).unwrap();
        assert_eq!(f.preview(&a, (1, 30), Basis::Cost).math.total_minor, 0);
    }

    #[test]
    fn invoicing_before_the_period_ends_never_exceeds_the_share() {
        let f = Fixture::new();
        let a = f.project("a");
        f.subscribe("anthropic", 6000);
        f.usage(Some(&a), "anthropic", 5, 100);
        let first = f.draft(&a, (1, 15));
        assert_eq!(first.total_minor, 6000);
        finalize(&f.db, &first).unwrap();
        f.usage(Some(&a), "anthropic", 20, 100);
        assert_eq!(f.preview(&a, (16, 30), Basis::Cost).math.total_minor, 0);
    }

    #[test]
    fn covered_usage_is_not_also_charged_at_api_prices() {
        let f = Fixture::new();
        let (a, b) = (f.project("a"), f.project("b"));
        f.subscribe("anthropic", 20000);
        f.usage(Some(&a), "anthropic", 5, 9000);
        f.usage(Some(&a), "openai", 5, 700);
        f.usage(Some(&b), "openai", 5, 5000);
        let m = f.preview(&a, (1, 30), Basis::Cost).math;
        assert_eq!(m.subscription_allocation_minor, 20000);
        assert_eq!(m.api_equivalent_minor, 700);
        // b never used the Anthropic plan, so it pays only for its own API use.
        let m = f.preview(&b, (1, 30), Basis::Cost).math;
        assert_eq!((m.subscription_allocation_minor, m.total_minor), (0, 5000));
        // The API basis charges usage only, never the subscription.
        let m = f.preview(&a, (1, 30), Basis::Api).math;
        assert_eq!((m.subscription_allocation_minor, m.total_minor), (0, 9700));
    }

    #[test]
    fn client_costs_add_up_to_what_was_paid() {
        let f = Fixture::new();
        let (a, b) = (f.project("a"), f.project("b"));
        f.subscribe("anthropic", 20000);
        f.usage(Some(&a), "anthropic", 5, 5000);
        f.usage(Some(&b), "anthropic", 6, 2500);
        f.usage(None, "anthropic", 7, 2500);
        f.usage(Some(&b), "openai", 8, 400);
        assert_eq!(f.client("a").total_minor, 10000);
        let cb = f.client("b");
        assert_eq!((cb.subscription_minor, cb.api_minor), (5000, 400));
        assert_eq!(cb.api_value_minor, 2900);
        // Unassigned usage keeps its own cost instead of inflating clients.
        assert_eq!(f.client(UNASSIGNED).total_minor, 5000);
        let sum: i64 = f.costs().clients.iter().map(|c| c.total_minor).sum();
        assert_eq!(sum, 20000 + 400);
        // The report and the invoice agree.
        assert_eq!(f.preview(&b, (1, 30), Basis::Cost).math.base_minor, 5400);
    }

    #[test]
    fn unused_subscription_is_reported_not_hidden() {
        let f = Fixture::new();
        let a = f.project("a");
        f.usage(Some(&a), "openai", 5, 100);
        f.subscribe("openai", 2000);
        let mut idle = f.subscribe("openai", 3000);
        idle.id = new_id();
        idle.period_start = "2026-10-01".into();
        idle.period_end = "2026-11-02".into();
        f.db.add_subscription(&idle).unwrap();
        assert_eq!(f.costs().notes.len(), 1);
    }

    #[test]
    fn unmatched_subscription_is_an_extra_cost_with_a_note() {
        let f = Fixture::new();
        let a = f.project("a");
        f.usage(Some(&a), "openai", 5, 100);
        f.subscribe("cursor", 2000);
        let c = f.client("a");
        assert_eq!((c.subscription_minor, c.api_minor), (2000, 100));
        assert!(f.costs().notes[0].contains("cursor"));
    }

    #[test]
    fn stale_drafts_are_refused() {
        let f = Fixture::new();
        let a = f.project("a");
        f.subscribe("anthropic", 6000);
        f.usage(Some(&a), "anthropic", 5, 100);
        let (one, two) = (f.draft(&a, (1, 30)), f.draft(&a, (1, 30)));
        finalize(&f.db, &one).unwrap();
        assert!(finalize(&f.db, &two).is_err());
        // Usage collected after the draft would otherwise be marked billed for free.
        let b = f.project("b");
        f.usage(Some(&b), "openai", 5, 100);
        let draft = f.draft(&b, (1, 30));
        f.usage(Some(&b), "openai", 6, 100);
        assert!(finalize(&f.db, &draft).is_err());
        finalize(&f.db, &f.draft(&b, (1, 30))).unwrap();
    }

    #[test]
    fn month_window_bounds() {
        assert_eq!(
            month_window("2026-11").unwrap(),
            (NOV.0.into(), NOV.1.into())
        );
        assert_eq!(month_window("2026-12").unwrap().1, "2027-01-01T00:00:00Z");
        assert!(month_window("nope").is_err());
    }
}
