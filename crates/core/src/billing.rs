//! Hybrid billing: base = API-equivalent + subscription allocation;
//! total = base + markup% (+/- adjustments) + tax.

use crate::div_round_half_up;

#[derive(Debug, Clone, PartialEq)]
pub struct BillingRule {
    pub markup_basis_points: i64, // 2000 = 20%
    pub tax_basis_points: i64,    // 1800 = 18% GST
    pub fixed_fee_minor: i64,
    pub minimum_charge_minor: Option<i64>,
    pub maximum_charge_minor: Option<i64>,
    pub discount_basis_points: i64,
}

impl Default for BillingRule {
    fn default() -> Self {
        Self {
            markup_basis_points: 2000,
            tax_basis_points: 0,
            fixed_fee_minor: 0,
            minimum_charge_minor: None,
            maximum_charge_minor: None,
            discount_basis_points: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InvoiceMath {
    pub api_equivalent_minor: i64,
    pub subscription_allocation_minor: i64,
    pub base_minor: i64,
    pub markup_minor: i64,
    pub fixed_fee_minor: i64,
    pub discount_minor: i64,
    pub subtotal_minor: i64,
    pub tax_minor: i64,
    pub total_minor: i64,
}

pub fn compute_invoice(
    api_equivalent_minor: i64,
    subscription_allocation_minor: i64,
    rule: &BillingRule,
    manual_adjustment_minor: i64,
) -> InvoiceMath {
    let base = api_equivalent_minor + subscription_allocation_minor;
    let markup = div_round_half_up(base as i128 * rule.markup_basis_points as i128, 10_000);
    let mut subtotal = base + markup + rule.fixed_fee_minor + manual_adjustment_minor;
    let discount = div_round_half_up(
        (subtotal.max(0)) as i128 * rule.discount_basis_points as i128,
        10_000,
    );
    subtotal -= discount;
    if let Some(min) = rule.minimum_charge_minor {
        if subtotal > 0 && subtotal < min {
            subtotal = min;
        }
    }
    if let Some(max) = rule.maximum_charge_minor {
        if subtotal > max {
            subtotal = max;
        }
    }
    let tax = div_round_half_up(
        subtotal.max(0) as i128 * rule.tax_basis_points as i128,
        10_000,
    );
    InvoiceMath {
        api_equivalent_minor,
        subscription_allocation_minor,
        base_minor: base,
        markup_minor: markup,
        fixed_fee_minor: rule.fixed_fee_minor,
        discount_minor: discount,
        subtotal_minor: subtotal,
        tax_minor: tax,
        total_minor: subtotal + tax,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_example() {
        // API 200000 + alloc 30000 = 230000; 20% markup=46000; total 276000
        let m = compute_invoice(200000, 30000, &BillingRule::default(), 0);
        assert_eq!(m.base_minor, 230000);
        assert_eq!(m.markup_minor, 46000);
        assert_eq!(m.total_minor, 276000);
    }

    #[test]
    fn tax_applied_after_markup() {
        let rule = BillingRule {
            tax_basis_points: 1800,
            ..Default::default()
        };
        let m = compute_invoice(10000, 0, &rule, 0);
        // base 10000, markup 2000, subtotal 12000, tax 2160, total 14160
        assert_eq!(m.total_minor, 14160);
    }

    #[test]
    fn minimum_charge() {
        let rule = BillingRule {
            markup_basis_points: 0,
            minimum_charge_minor: Some(5000),
            ..Default::default()
        };
        let m = compute_invoice(100, 0, &rule, 0);
        assert_eq!(m.total_minor, 5000);
    }

    #[test]
    fn discount_and_adjustment() {
        let rule = BillingRule {
            markup_basis_points: 0,
            discount_basis_points: 1000, // 10%
            ..Default::default()
        };
        let m = compute_invoice(10000, 0, &rule, -1000);
        // subtotal pre-discount 9000, discount 900, total 8100
        assert_eq!(m.total_minor, 8100);
    }
}
