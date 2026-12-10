# Billing

## Subscription allocation

`devmeter subscription allocate` distributes each recorded payment across
registered projects:

- **usage_weighted** (default): proportional to API-equivalent cost in the
  subscription period (internal projects included).
- **equal**: even split.

Uses largest-remainder rounding so allocations sum **exactly** to the
payment. Reallocation replaces prior results for that subscription.

## Hybrid invoice

```
base     = API-equivalent (converted to invoice currency)
         + subscription allocation (converted)
markup   = base × markup%        (default 20%, per project/client/global rules)
subtotal = base + markup + fixed fee ± manual adjustment − discount
           (then min/max clamp)
total    = subtotal + tax%
```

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
  and re-renders the PDF. Re-finalizing or editing is rejected.
- Corrections after finalization use new invoices/adjustments — history
  is never rewritten.

Invoice descriptions disclose API-equivalent vs allocated subscription
amounts separately. Internal projects can be allocated costs but are
normally excluded from client invoices by selecting the client project.
