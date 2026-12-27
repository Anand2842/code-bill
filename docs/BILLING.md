# Billing

## What usage costs

Every piece of usage is counted once:

- **Covered** by a subscription (same provider, inside its period): it costs
  its share of that payment.
- **Not covered**: it costs its API price.

`devmeter costs`, the dashboard and invoices all use this rule.

## Subscription shares

Shares are computed from current usage whenever they are needed;
`devmeter subscription allocate` shows them and can change the method:

- **usage_weighted** (default): proportional to the API price of the usage
  the subscription covers. Usage not assigned to a project keeps its own
  share, so clients never pay for it.
- **equal**: even split between projects that used it.

Shares sum **exactly** to the payment (largest-remainder rounding). If a
subscription's provider has no collected usage at all (for example Cursor),
it is split over all usage. A payment with no usage to split it by is
listed as not included.

## Invoices

```
base     = subscription share of the unbilled usage in this period
         + API price of its uncovered usage          (both converted)
markup   = base × markup%        (default 20%, per project/client/global rules)
subtotal = base + markup + fixed fee ± manual adjustment − discount
           (then min/max clamp)
total    = subtotal + tax%
```

`--basis api` charges API prices for all usage and no subscription share.

Finalized invoices record what they charged of each subscription
(`invoice_subscription_charges`), so several invoices in one subscription
period never add up to more than the project's share.

Rules resolve project → client → global (`billing_rules` table; set via
DB/config — CLI overrides exist on preview/generate for one-off runs).

Conversions go through USD with the configured rational FX rates; the
rate used is stored in the invoice snapshot.

## Lifecycle

`DRAFT → FINALIZED → SENT/PAID` (+ `PARTIALLY_PAID/CANCELLED/CREDITED`).

- `invoice preview` writes nothing.
- `invoice generate` creates a DRAFT with a full JSON snapshot (events,
  token totals, by-agent/by-model breakdowns, FX, catalogue version) and
  renders PDF + CSV evidence. **Events are not marked yet.**
- `invoice finalize` makes it immutable, marks period events invoiced,
  and re-renders the PDF. Re-finalizing or editing is rejected. A draft is
  refused when its usage or subscription share was billed or changed since
  it was generated; generate a new one.
- Corrections after finalization use new invoices/adjustments — history
  is never rewritten.

Invoice descriptions disclose API-equivalent vs allocated subscription
amounts separately. Internal projects can be allocated costs but are
normally excluded from client invoices by selecting the client project.
