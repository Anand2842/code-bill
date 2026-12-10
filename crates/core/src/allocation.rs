//! Subscription allocation: distribute a recorded subscription payment
//! across projects. Allocations always reconcile exactly with the payment
//! (largest-remainder method distributes the rounding residue).

use crate::div_round_half_up;
use crate::error::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocationMethod {
    /// Proportional to API-equivalent cost (default).
    UsageWeighted,
    /// Split evenly across eligible projects.
    Equal,
}

impl AllocationMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            AllocationMethod::UsageWeighted => "usage_weighted",
            AllocationMethod::Equal => "equal",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "usage_weighted" => Some(AllocationMethod::UsageWeighted),
            "equal" => Some(AllocationMethod::Equal),
            _ => None,
        }
    }
}

/// Distribute `total_minor` across projects given weights (API-equivalent
/// minor units per project). For `Equal`, pass all weights as 1.
///
/// Returns allocations in input order, summing exactly to `total_minor`.
/// Zero-weight projects receive zero under usage-weighted allocation.
pub fn allocate(total_minor: i64, weights: &[i64], method: AllocationMethod) -> Result<Vec<i64>> {
    if weights.is_empty() {
        return Ok(vec![]);
    }
    let effective: Vec<i128> = match method {
        AllocationMethod::UsageWeighted => weights.iter().map(|w| (*w).max(0) as i128).collect(),
        AllocationMethod::Equal => vec![1i128; weights.len()],
    };
    let base: i128 = effective.iter().sum();
    if base == 0 {
        return Err(CoreError::ZeroAllocationBase);
    }
    let total = total_minor as i128;
    // Floor allocation + largest remainder distribution.
    let mut floors: Vec<i128> = Vec::with_capacity(weights.len());
    let mut remainders: Vec<(usize, i128)> = Vec::with_capacity(weights.len());
    for (i, w) in effective.iter().enumerate() {
        let exact_num = total * w; // share = exact_num / base
        let floor = exact_num.div_euclid(base);
        let rem = exact_num.rem_euclid(base);
        floors.push(floor);
        remainders.push((i, rem));
    }
    let allocated: i128 = floors.iter().sum();
    let mut residue = total - allocated;
    remainders.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for (idx, _) in remainders {
        if residue == 0 {
            break;
        }
        if effective[idx] == 0 && method == AllocationMethod::UsageWeighted {
            continue;
        }
        floors[idx] += 1;
        residue -= 1;
    }
    Ok(floors.iter().map(|v| *v as i64).collect())
}

/// Convenience: usage-weighted allocation used by the CLI.
pub fn allocate_usage_weighted(total_minor: i64, api_equivalent: &[i64]) -> Result<Vec<i64>> {
    allocate(total_minor, api_equivalent, AllocationMethod::UsageWeighted)
}

pub fn weighted_share(total_minor: i64, weight: i64, base: i64) -> i64 {
    if base == 0 {
        return 0;
    }
    div_round_half_up(total_minor as i128 * weight as i128, base as i128)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_weighted_reconciles() {
        // Rs 4,800.00 = 480000 paise; weights 2000/1500/1000/500 (total 5000)
        let allocs = allocate_usage_weighted(480000, &[200000, 150000, 100000, 50000]).unwrap();
        assert_eq!(allocs, vec![192000, 144000, 96000, 48000]);
        assert_eq!(allocs.iter().sum::<i64>(), 480000);
    }

    #[test]
    fn odd_amount_reconciles_via_largest_remainder() {
        let allocs = allocate_usage_weighted(100, &[1, 1, 1]).unwrap();
        assert_eq!(allocs.iter().sum::<i64>(), 100);
        assert_eq!(allocs, vec![34, 33, 33]);
    }

    #[test]
    fn equal_split() {
        let allocs = allocate(90, &[5, 9, 2], AllocationMethod::Equal).unwrap();
        assert_eq!(allocs, vec![30, 30, 30]);
    }

    #[test]
    fn zero_weight_gets_zero() {
        let allocs = allocate_usage_weighted(1000, &[100, 0, 100]).unwrap();
        assert_eq!(allocs, vec![500, 0, 500]);
    }

    #[test]
    fn zero_base_errors() {
        assert!(allocate_usage_weighted(100, &[0, 0]).is_err());
    }
}
