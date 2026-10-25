//! Live reservations shared by a listener and every narrowed scope.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Debug)]
struct Limit {
    maximum: usize,
    used: AtomicUsize,
}

#[derive(Clone, Debug)]
pub(super) struct Budget(Arc<[Arc<Limit>]>);

impl Budget {
    pub fn new(maximum: usize) -> Self {
        Self(Arc::from([Arc::new(Limit {
            maximum,
            used: AtomicUsize::new(0),
        })]))
    }
    pub fn narrowed(&self, maximum: usize) -> Self {
        let mut limits = self.0.to_vec();
        limits.push(Arc::new(Limit {
            maximum,
            used: AtomicUsize::new(0),
        }));
        Self(limits.into())
    }
    pub fn reserve(&self, amount: usize) -> Option<Reservation> {
        let mut reservation = Reservation {
            budget: self.clone(),
            amount: 0,
        };
        reservation.grow(amount).then_some(reservation)
    }
    pub fn used(&self) -> usize {
        self.0.last().unwrap().used.load(Ordering::Acquire)
    }
}

#[derive(Debug)]
pub(super) struct Reservation {
    budget: Budget,
    amount: usize,
}

impl Reservation {
    pub fn grow(&mut self, amount: usize) -> bool {
        let Some(total) = self.amount.checked_add(amount) else {
            return false;
        };
        for (index, limit) in self.budget.0.iter().enumerate() {
            if limit
                .used
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                    used.checked_add(amount)
                        .filter(|next| *next <= limit.maximum)
                })
                .is_err()
            {
                for previous in &self.budget.0[..index] {
                    previous.used.fetch_sub(amount, Ordering::AcqRel);
                }
                return false;
            }
        }
        self.amount = total;
        true
    }
    pub fn shrink(&mut self, amount: usize) {
        assert!(amount <= self.amount);
        for limit in self.budget.0.iter() {
            limit.used.fetch_sub(amount, Ordering::AcqRel);
        }
        self.amount -= amount;
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.shrink(self.amount);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refused_growth_rolls_back_each_ancestor_and_drop_returns_every_byte() {
        let root = Budget::new(10);
        let child = root.narrowed(3);
        let mut held = child.reserve(2).unwrap();
        assert!(!held.grow(2));
        assert_eq!((root.used(), child.used()), (2, 2));
        assert!(held.grow(1));
        let sibling = root.narrowed(10);
        let other = sibling.reserve(7).unwrap();
        assert!(root.reserve(1).is_none());
        drop(held);
        assert_eq!((root.used(), child.used()), (7, 0));
        drop(other);
        assert_eq!(root.used(), 0);
    }
    #[test]
    fn concurrent_scopes_never_exceed_the_parent() {
        let root = Budget::new(4);
        std::thread::scope(|scope| {
            for _ in 0..12 {
                let root = root.clone();
                scope.spawn(move || {
                    for _ in 0..1000 {
                        let held = root.reserve(1);
                        assert!(root.used() <= 4);
                        drop(held);
                    }
                });
            }
        });
        assert_eq!(root.used(), 0);
    }
}
