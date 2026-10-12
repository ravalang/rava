//! Totals that narrowings add to a grant's lineage. A root grant keeps its own counter; each
//! narrowing that sets a smaller total adds one ledger, which the narrowed grant and its own
//! narrowings share. Every transfer through a grant also spends on each ledger in its chain.
//! Reservations hold no lock: they take what every ledger can give, return what was not used,
//! and never let a ledger go above its total.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Debug)]
pub(crate) struct Ledger {
    total: u64,
    spent: AtomicU64,
}

/// The ledgers narrowings added, root first; empty when no narrowing set a total.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ledgers(Vec<Arc<Ledger>>);

impl Ledgers {
    /// The chain with one more ledger of `total`, or `None` when `total` is larger than the
    /// smallest total the chain, or the grant's own total `own`, already has.
    pub(crate) fn with_total(&self, total: u64, own: Option<u64>) -> Option<Self> {
        if self.smallest(own).is_some_and(|smallest| total > smallest) {
            return None;
        }
        let mut ledgers = self.0.clone();
        ledgers.push(Arc::new(Ledger {
            total,
            spent: AtomicU64::new(0),
        }));
        Some(Self(ledgers))
    }

    /// The smallest total in the chain and `own`.
    pub(crate) fn smallest(&self, own: Option<u64>) -> Option<u64> {
        self.0.iter().map(|ledger| ledger.total).chain(own).min()
    }

    /// Bytes every ledger can still give; `u64::MAX` for an empty chain.
    pub(crate) fn available(&self) -> u64 {
        self.0
            .iter()
            .map(|ledger| {
                ledger
                    .total
                    .saturating_sub(ledger.spent.load(Ordering::Acquire))
            })
            .min()
            .unwrap_or(u64::MAX)
    }

    /// Reserves up to `wanted` on every ledger; the reservation returns what it does not commit.
    pub(crate) fn reserve(&self, wanted: u64) -> Reservation {
        let mut amount = wanted;
        let mut taken: Vec<(Arc<Ledger>, u64)> = Vec::with_capacity(self.0.len());
        for ledger in &self.0 {
            let previous = ledger
                .spent
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |spent| {
                    Some(spent + amount.min(ledger.total.saturating_sub(spent)))
                })
                .expect("infallible update");
            let got = amount.min(ledger.total.saturating_sub(previous));
            taken.push((ledger.clone(), got));
            amount = got;
        }
        // Earlier ledgers gave more than a later one could; return the difference.
        for (ledger, got) in &mut taken {
            ledger.spent.fetch_sub(*got - amount, Ordering::AcqRel);
            *got = amount;
        }
        Reservation {
            ledgers: taken.into_iter().map(|(ledger, _)| ledger).collect(),
            remaining: amount,
        }
    }

    /// Spends exactly `count` on every ledger, or nothing when one cannot give it.
    pub(crate) fn charge(&self, count: u64) -> bool {
        let mut reservation = self.reserve(count);
        if reservation.remaining < count {
            return false;
        }
        reservation.commit(count);
        true
    }
}

/// Bytes reserved on every ledger of a chain. Dropping it returns what was not committed.
#[derive(Debug)]
pub(crate) struct Reservation {
    ledgers: Vec<Arc<Ledger>>,
    remaining: u64,
}

impl Reservation {
    pub(crate) fn remaining(&self) -> u64 {
        self.remaining
    }
    pub(crate) fn commit(&mut self, count: u64) {
        self.remaining -= count.min(self.remaining);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        for ledger in &self.ledgers {
            ledger.spent.fetch_sub(self.remaining, Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_spends_on_every_ledger_and_returns_what_is_unused() {
        let parent = Ledgers::default().with_total(15, None).unwrap();
        let first = parent.with_total(10, None).unwrap();
        let second = parent.with_total(10, None).unwrap();
        assert!(parent.with_total(16, None).is_none());
        assert!(first.charge(8));
        assert_eq!(first.available(), 2);
        assert_eq!(second.available(), 7, "the parent's 15 bounds the sibling");
        let mut reservation = second.reserve(9);
        assert_eq!(reservation.remaining(), 7);
        reservation.commit(3);
        drop(reservation);
        assert_eq!(second.available(), 4);
        assert_eq!(parent.available(), 4);
        assert!(!first.charge(3));
        assert!(first.charge(2));
        assert_eq!(Ledgers::default().available(), u64::MAX);
        assert_eq!(parent.smallest(Some(12)), Some(12));
    }
}
