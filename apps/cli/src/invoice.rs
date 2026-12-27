//! Invoice computation, PDF and CSV rendering.

use crate::costs::{share_in_window, split_subscription};
use devmeter_core::billing::{BillingRule, InvoiceMath, compute_invoice};
use devmeter_core::{convert_minor, exact_to_minor, format_minor};
use devmeter_db::{CostFilter, InvoiceRow, Ledger, SubscriptionCharge};
use std::path::Path;

/// What an invoice charges for usage before markup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Basis {
    /// Real cost: subscription share for covered usage, API price for the rest.
    Cost,
    /// API price for all usage; subscriptions are not charged.
    Api,
}

pub struct InvoicePreview {
    pub basis: Basis,
    pub charges: Vec<SubscriptionCharge>,
    pub math: InvoiceMath,
    pub currency: String,
    pub fx_num: i64,
    pub fx_den: i64,
    pub api_equivalent_usd_minor: i64,
    pub events: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub unpriced_events: i64,
    pub by_agent: Vec<(String, i64, i64, i64, i64)>,
    pub by_model: Vec<(String, i64, i64, i64, i64)>,
}

/// Build billing rule for a project: project scope > client scope > global.
pub fn resolve_rule(ledger: &Ledger, project_id: &str, client_id: Option<&str>) -> BillingRule {
    let mut rule = BillingRule::default();
    if let Ok(Some((m, t))) = ledger.billing_rule("project", Some(project_id)) {
        rule.markup_basis_points = m;
        rule.tax_basis_points = t;
        return rule;
    }
    if let Some(cid) = client_id {
        if let Ok(Some((m, t))) = ledger.billing_rule("client", Some(cid)) {
            rule.markup_basis_points = m;
            rule.tax_basis_points = t;
            return rule;
        }
    }
    if let Ok(Some((m, t))) = ledger.billing_rule("global", None) {
        rule.markup_basis_points = m;
        rule.tax_basis_points = t;
    }
    rule
}

/// Convert USD minor to target minor using config FX.
pub fn to_currency(cfg: &crate::config::Config, usd_minor: i64, target: &str) -> i64 {
    match cfg.fx("USD", target) {
        Some((n, d)) => convert_minor(usd_minor, n, d),
        None => usd_minor,
    }
}

/// Convert an amount (minor) from one currency to another via USD.
pub fn convert_between(
    cfg: &crate::config::Config,
    amount_minor: i64,
    from: &str,
    to: &str,
) -> i64 {
    if from.eq_ignore_ascii_case(to) {
        return amount_minor;
    }
    // from -> USD -> to
    let usd = match cfg.fx(from, "USD") {
        Some((n, d)) => convert_minor(amount_minor, n, d),
        None => amount_minor,
    };
    match cfg.fx("USD", to) {
        Some((n, d)) => convert_minor(usd, n, d),
        None => usd,
    }
}

pub fn preview(
    ledger: &Ledger,
    cfg: &crate::config::Config,
    project_id: &str,
    client_id: Option<&str>,
    currency: &str,
    from: &str,
    to: &str,
    override_markup_bp: Option<i64>,
    override_tax_bp: Option<i64>,
    basis: Basis,
) -> anyhow::Result<InvoicePreview> {
    let summary = ledger.summary(Some(project_id), None, Some(from), Some(to), true)?;
    let mut rule = resolve_rule(ledger, project_id, client_id);
    if let Some(m) = override_markup_bp {
        rule.markup_basis_points = m;
    }
    if let Some(t) = override_tax_bp {
        rule.tax_basis_points = t;
    }
    // Subscription shares of this period's unbilled usage, capped so that all
    // invoices together never charge more than the project's full share.
    let mut alloc_minor: i64 = 0;
    let mut charges = Vec::new();
    if basis == Basis::Cost {
        for sub in ledger.list_subscriptions()? {
            let shares = split_subscription(ledger, &sub)?;
            let Some(share) = shares
                .iter()
                .find(|s| s.project_id.as_deref() == Some(project_id))
            else {
                continue;
            };
            let left = share.allocation_minor - ledger.subscription_charged(&sub.id, project_id)?;
            let amount_minor = share_in_window(ledger, &sub, share, from, to, true)?
                .min(left)
                .max(0);
            if amount_minor == 0 {
                continue;
            }
            alloc_minor += convert_between(cfg, amount_minor, &sub.currency, currency);
            charges.push(SubscriptionCharge {
                subscription_id: sub.id,
                amount_minor,
                allocation_minor: share.allocation_minor,
            });
        }
    }
    let api_exact = ledger.exact_cost(&CostFilter {
        project_id: Some(project_id),
        from,
        to,
        unbilled_only: true,
        uncovered_only: basis == Basis::Cost,
        ..Default::default()
    })?;
    let api_target = to_currency(cfg, exact_to_minor(api_exact), currency);
    let (fx_num, fx_den) = cfg.fx("USD", currency).unwrap_or((1, 1));
    let math = compute_invoice(api_target, alloc_minor, &rule, 0);
    Ok(InvoicePreview {
        basis,
        charges,
        math,
        currency: currency.to_string(),
        fx_num,
        fx_den,
        api_equivalent_usd_minor: summary.api_equivalent_usd_minor,
        events: summary.events,
        input_tokens: summary.input_tokens,
        output_tokens: summary.output_tokens,
        cache_read_tokens: summary.cache_read_tokens,
        cache_write_tokens: summary.cache_write_tokens,
        unpriced_events: summary.unpriced_events,
        by_agent: ledger.breakdown_by("agent", Some(project_id))?,
        by_model: ledger.breakdown_by("model", Some(project_id))?,
    })
}

pub fn to_invoice_row(
    ledger: &Ledger,
    p: &InvoicePreview,
    project_id: &str,
    client_id: Option<&str>,
    from: &str,
    to: &str,
    status: &str,
) -> anyhow::Result<InvoiceRow> {
    Ok(InvoiceRow {
        id: devmeter_db::new_id(),
        number: ledger.next_invoice_number()?,
        client_id: client_id.map(str::to_string),
        project_id: Some(project_id.to_string()),
        period_start: from.to_string(),
        period_end: to.to_string(),
        status: status.to_string(),
        currency: p.currency.clone(),
        api_equivalent_minor: p.math.api_equivalent_minor,
        subscription_allocation_minor: p.math.subscription_allocation_minor,
        markup_minor: p.math.markup_minor,
        tax_minor: p.math.tax_minor,
        total_minor: p.math.total_minor,
        created_at: devmeter_db::now_rfc3339(),
        finalized_at: None,
    })
}

/// Finalize a draft and mark its usage as billed. Refuses drafts whose usage
/// or subscription share changed since they were generated, because that would
/// bill something twice or not at all. Returns the number of events marked.
pub fn finalize(ledger: &Ledger, inv: &InvoiceRow) -> anyhow::Result<usize> {
    let project_id = inv.project_id.clone().unwrap_or_default();
    let from = format!("{}T00:00:00Z", inv.period_start);
    let to = crate::next_day(&inv.period_end);
    if inv.finalized_at.is_none() {
        let snap: serde_json::Value =
            serde_json::from_str(&ledger.invoice_snapshot(&inv.id)?.unwrap_or_default())?;
        let again = "generate a new draft for this period and finalize that one";
        if snap.get("basis").is_none() {
            anyhow::bail!(
                "draft {} was made by an older DevMeter that could overcharge; {again}",
                inv.number
            );
        }
        let now = ledger.summary(Some(&project_id), None, Some(&from), Some(&to), true)?;
        if snap["events"].as_i64() != Some(now.events) {
            anyhow::bail!(
                "usage changed since draft {} was generated; {again}",
                inv.number
            );
        }
        for c in ledger.invoice_charges(&inv.id)? {
            let charged = ledger.subscription_charged(&c.subscription_id, &project_id)?;
            if charged + c.amount_minor > c.allocation_minor {
                anyhow::bail!(
                    "another invoice already charged part of the subscription in draft {}; {again}",
                    inv.number
                );
            }
        }
    }
    ledger.finalize_invoice(&inv.id)?;
    Ok(ledger.mark_events_invoiced(&inv.id, &project_id, &from, &to)?)
}

pub fn snapshot_json(
    p: &InvoicePreview,
    project_name: &str,
    client_name: Option<&str>,
    catalogue_version: &str,
) -> String {
    serde_json::json!({
        "basis": match p.basis { Basis::Cost => "cost", Basis::Api => "api" },
        "project": project_name,
        "client": client_name,
        "currency": p.currency,
        "fx_usd_to_currency": {"num": p.fx_num, "den": p.fx_den},
        "catalogue_version": catalogue_version,
        "events": p.events,
        "input_tokens": p.input_tokens,
        "output_tokens": p.output_tokens,
        "cache_read_tokens": p.cache_read_tokens,
        "cache_write_tokens": p.cache_write_tokens,
        "unpriced_events": p.unpriced_events,
        "api_equivalent_usd_minor": p.api_equivalent_usd_minor,
        "api_equivalent_minor": p.math.api_equivalent_minor,
        "subscription_allocation_minor": p.math.subscription_allocation_minor,
        "base_minor": p.math.base_minor,
        "markup_minor": p.math.markup_minor,
        "fixed_fee_minor": p.math.fixed_fee_minor,
        "discount_minor": p.math.discount_minor,
        "subtotal_minor": p.math.subtotal_minor,
        "tax_minor": p.math.tax_minor,
        "total_minor": p.math.total_minor,
        "by_agent": p.by_agent.iter().map(|(k,e,i,o,c)| serde_json::json!({"agent":k,"events":e,"input_tokens":i,"output_tokens":o,"api_equivalent_usd_minor":c})).collect::<Vec<_>>(),
        "by_model": p.by_model.iter().map(|(k,e,i,o,c)| serde_json::json!({"model":k,"events":e,"input_tokens":i,"output_tokens":o,"api_equivalent_usd_minor":c})).collect::<Vec<_>>(),
        "generated_at": devmeter_db::now_rfc3339(),
    })
    .to_string()
}

pub fn write_csv(
    path: &Path,
    ledger: &Ledger,
    project_id: &str,
    from: &str,
    to: &str,
) -> anyhow::Result<usize> {
    let events = ledger.events_for_project(project_id, from, to, false)?;
    let mut wtr = csv::Writer::from_path(path)?;
    wtr.write_record([
        "occurred_at",
        "agent",
        "model",
        "session_id",
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
        "api_equivalent_usd_minor",
        "confidence",
        "api_equivalent_usd",
    ])?;
    for e in &events {
        let g = |k: &str| {
            e.get(k)
                .map(|v| {
                    if v.is_null() {
                        String::new()
                    } else {
                        v.to_string()
                    }
                })
                .unwrap_or_default()
        };
        wtr.write_record([
            g("occurred_at"),
            g("agent"),
            g("model"),
            g("session_id"),
            g("input_tokens"),
            g("output_tokens"),
            g("cache_read_tokens"),
            g("cache_write_tokens"),
            g("reasoning_tokens"),
            g("api_equivalent_usd_minor"),
            g("confidence"),
            e["api_equivalent_usd"].as_str().unwrap_or("").to_string(),
        ])?;
    }
    wtr.flush()?;
    Ok(events.len())
}

pub fn write_pdf(
    path: &Path,
    inv: &InvoiceRow,
    project_name: &str,
    client_name: Option<&str>,
    dev_line: Option<&str>,
) -> anyhow::Result<()> {
    use printpdf::*;
    let (doc, page1, layer1) = PdfDocument::new(
        format!("DevMeter Invoice {}", inv.number),
        Mm(210.0),
        Mm(297.0),
        "Layer 1",
    );
    let helv = doc.add_builtin_font(BuiltinFont::Helvetica)?;
    let helvb = doc.add_builtin_font(BuiltinFont::HelveticaBold)?;
    fn push_line(
        lines: &mut Vec<(String, f32, f32, bool)>,
        y: &mut f32,
        s: &str,
        size: f32,
        bold: bool,
    ) {
        lines.push((s.to_string(), size, *y, bold));
        *y -= size + 4.0;
    }
    let mut lines: Vec<(String, f32, f32, bool)> = Vec::new();
    let mut y = 282.0f32;
    push_line(
        &mut lines,
        &mut y,
        "DEVMETER \u{2014} AI USAGE INVOICE",
        20.0,
        true,
    );
    y -= 4.0;
    if let Some(d) = dev_line {
        push_line(&mut lines, &mut y, d, 11.0, false);
    }
    push_line(
        &mut lines,
        &mut y,
        &format!("Invoice: {}", inv.number),
        12.0,
        true,
    );
    push_line(
        &mut lines,
        &mut y,
        &format!("Project: {}", project_name),
        11.0,
        false,
    );
    if let Some(c) = client_name {
        push_line(&mut lines, &mut y, &format!("Client: {}", c), 11.0, false);
    }
    push_line(
        &mut lines,
        &mut y,
        &format!("Billing period: {} to {}", inv.period_start, inv.period_end),
        11.0,
        false,
    );
    push_line(
        &mut lines,
        &mut y,
        &format!("Status: {}", inv.status),
        11.0,
        false,
    );
    y -= 6.0;
    let money = |v: i64| format_minor(v, 2);
    let cur = &inv.currency;
    push_line(
        &mut lines,
        &mut y,
        &format!(
            "AI usage at API prices         {} {:>12}",
            cur,
            money(inv.api_equivalent_minor)
        ),
        11.0,
        false,
    );
    push_line(
        &mut lines,
        &mut y,
        &format!(
            "Subscription allocation        {} {:>12}",
            cur,
            money(inv.subscription_allocation_minor)
        ),
        11.0,
        false,
    );
    push_line(
        &mut lines,
        &mut y,
        &format!(
            "Markup                         {} {:>12}",
            cur,
            money(inv.markup_minor)
        ),
        11.0,
        false,
    );
    push_line(
        &mut lines,
        &mut y,
        &format!(
            "Tax                            {} {:>12}",
            cur,
            money(inv.tax_minor)
        ),
        11.0,
        false,
    );
    y -= 2.0;
    push_line(
        &mut lines,
        &mut y,
        &format!(
            "TOTAL                          {} {:>12}",
            cur,
            money(inv.total_minor)
        ),
        14.0,
        true,
    );
    y -= 10.0;
    push_line(
        &mut lines,
        &mut y,
        "Notes: AI usage is valued at published provider API prices for the",
        9.0,
        false,
    );
    push_line(
        &mut lines,
        &mut y,
        "recorded tokens. Subscription allocation is this usage's",
        9.0,
        false,
    );
    push_line(
        &mut lines,
        &mut y,
        "share of recorded subscription payments. Generated locally by DevMeter;",
        9.0,
        false,
    );
    push_line(
        &mut lines,
        &mut y,
        "no AI was used to produce this invoice.",
        9.0,
        false,
    );
    let layer = doc.get_page(page1).get_layer(layer1);
    for (text, size, yy, bold) in &lines {
        let font = if *bold { &helvb } else { &helv };
        layer.use_text(text.clone(), *size, Mm(15.0), Mm(*yy), font);
    }
    let file = std::fs::File::create(path)?;
    let mut buf = std::io::BufWriter::new(file);
    doc.save(&mut buf)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_via_config() {
        let cfg = crate::config::Config::default();
        // $1.00 -> INR 92.76 => 9276 paise (2026-12-10 rate)
        assert_eq!(to_currency(&cfg, 100, "INR"), 9276);
        assert_eq!(to_currency(&cfg, 100, "USD"), 100);
        // 480000 paise (Rs 4800) -> USD: 480000 *2/167 = 5748.50 -> 5749? (round half up: 960000/167=5748.5 -> 5749)
        assert_eq!(
            convert_between(&cfg, 480000, "INR", "USD"),
            convert_minor(480000, 25, 2319)
        );
    }
}
