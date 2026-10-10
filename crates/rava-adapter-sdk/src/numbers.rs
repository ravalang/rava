//! Exact numbers at the boundary (Design 61 section 4): canonical sign and
//! little-endian `u32` magnitude limbs, never a machine width.
use std::cmp::Ordering;

/// An exact integer: zero has positive sign and no limbs; no high zero limb.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Integer {
    negative: bool,
    limbs: Vec<u32>,
}

impl Integer {
    pub fn zero() -> Self {
        Self {
            negative: false,
            limbs: Vec::new(),
        }
    }
    /// Canonical construction: refuses a high zero limb or a negative zero.
    pub fn from_limbs(negative: bool, limbs: Vec<u32>) -> Option<Self> {
        if limbs.last() == Some(&0) || (negative && limbs.is_empty()) {
            return None;
        }
        Some(Self { negative, limbs })
    }
    pub fn from_i64(value: i64) -> Self {
        let negative = value < 0;
        let mut magnitude = value.unsigned_abs();
        let mut limbs = Vec::new();
        while magnitude > 0 {
            limbs.push(magnitude as u32);
            magnitude >>= 32;
        }
        Self { negative, limbs }
    }
    pub fn from_u64(mut magnitude: u64) -> Self {
        let mut limbs = Vec::new();
        while magnitude > 0 {
            limbs.push(magnitude as u32);
            magnitude >>= 32;
        }
        Self {
            negative: false,
            limbs,
        }
    }
    pub fn is_negative(&self) -> bool {
        self.negative
    }
    pub fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }
    pub fn limbs(&self) -> &[u32] {
        &self.limbs
    }
    /// The value as `i64`, if it fits; never truncates.
    pub fn to_i64(&self) -> Option<i64> {
        if self.limbs.len() > 2 {
            return None;
        }
        let magnitude = self
            .limbs
            .iter()
            .rev()
            .fold(0u64, |total, limb| (total << 32) | u64::from(*limb));
        if self.negative {
            if magnitude <= i64::MAX as u64 + 1 {
                Some((magnitude as i128).wrapping_neg() as i64)
            } else {
                None
            }
        } else {
            i64::try_from(magnitude).ok()
        }
    }
    /// The value as `u64`, if it is nonnegative and fits.
    pub fn to_u64(&self) -> Option<u64> {
        if self.negative || self.limbs.len() > 2 {
            return None;
        }
        Some(
            self.limbs
                .iter()
                .rev()
                .fold(0u64, |total, limb| (total << 32) | u64::from(*limb)),
        )
    }
    /// The number of magnitude bits.
    pub fn bits(&self) -> u64 {
        match self.limbs.last() {
            None => 0,
            Some(high) => (self.limbs.len() as u64 - 1) * 32 + u64::from(32 - high.leading_zeros()),
        }
    }
    fn compare_magnitude(&self, other: &Self) -> Ordering {
        self.limbs
            .len()
            .cmp(&other.limbs.len())
            .then_with(|| self.limbs.iter().rev().cmp(other.limbs.iter().rev()))
    }
}

impl Ord for Integer {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => self.compare_magnitude(other),
            (true, true) => other.compare_magnitude(self),
        }
    }
}
impl PartialOrd for Integer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A nonnegative integer (Rava `Nat`).
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Natural(Integer);
impl Natural {
    pub fn new(integer: Integer) -> Option<Self> {
        (!integer.is_negative()).then_some(Self(integer))
    }
    pub fn from_u64(value: u64) -> Self {
        Self(Integer::from_u64(value))
    }
    pub fn integer(&self) -> &Integer {
        &self.0
    }
    pub fn into_integer(self) -> Integer {
        self.0
    }
    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }
}

/// A zero-based position (Rava `Index`).
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Index(Natural);
impl Index {
    pub fn new(natural: Natural) -> Self {
        Self(natural)
    }
    pub fn natural(&self) -> &Natural {
        &self.0
    }
    pub fn into_natural(self) -> Natural {
        self.0
    }
}

/// A one-based position (Rava `Position`): at least one.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Position(Natural);
impl Position {
    pub fn new(natural: Natural) -> Option<Self> {
        (!natural.is_zero()).then_some(Self(natural))
    }
    pub fn natural(&self) -> &Natural {
        &self.0
    }
    pub fn into_natural(self) -> Natural {
        self.0
    }
}

/// An exact rational: positive denominator, lowest terms. Construction
/// normalizes the sign and refuses a zero denominator; it does not reduce, so
/// a non-reduced pair is refused as a malformed value.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Rational {
    numerator: Integer,
    denominator: Natural,
}
impl Rational {
    /// Refuses a zero denominator or a pair not in lowest terms.
    pub fn new(numerator: Integer, denominator: Natural) -> Option<Self> {
        if denominator.is_zero() || !coprime(numerator.limbs(), denominator.integer().limbs()) {
            return None;
        }
        Some(Self {
            numerator,
            denominator,
        })
    }
    pub fn from_integer(integer: Integer) -> Self {
        Self {
            numerator: integer,
            denominator: Natural::from_u64(1),
        }
    }
    pub fn numerator(&self) -> &Integer {
        &self.numerator
    }
    pub fn denominator(&self) -> &Natural {
        &self.denominator
    }
}

/// Whether two magnitudes share no factor above one (Euclid on limbs).
fn coprime(left: &[u32], right: &[u32]) -> bool {
    let mut a = left.to_vec();
    let mut b = right.to_vec();
    if a.is_empty() {
        return b == [1];
    }
    while !b.is_empty() {
        let remainder = remainder(&a, &b);
        a = b;
        b = remainder;
    }
    a == [1]
}

/// `a mod b` by repeated subtraction of shifted divisors (bit-serial long division).
fn remainder(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut rest = a.to_vec();
    let bits_a = bits(&rest);
    let bits_b = bits(b);
    if bits_a < bits_b {
        return rest;
    }
    let mut shift = bits_a - bits_b;
    loop {
        let shifted = shift_left(b, shift);
        if compare(&rest, &shifted) != Ordering::Less {
            rest = subtract(&rest, &shifted);
        }
        if shift == 0 {
            break;
        }
        shift -= 1;
    }
    rest
}
fn bits(limbs: &[u32]) -> u64 {
    match limbs.last() {
        None => 0,
        Some(high) => (limbs.len() as u64 - 1) * 32 + u64::from(32 - high.leading_zeros()),
    }
}
fn trim(mut limbs: Vec<u32>) -> Vec<u32> {
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
    limbs
}
fn shift_left(limbs: &[u32], shift: u64) -> Vec<u32> {
    let words = (shift / 32) as usize;
    let bits = (shift % 32) as u32;
    let mut result = vec![0u32; words];
    let mut carry = 0u32;
    for limb in limbs {
        if bits == 0 {
            result.push(*limb);
        } else {
            result.push((limb << bits) | carry);
            carry = limb >> (32 - bits);
        }
    }
    if carry != 0 {
        result.push(carry);
    }
    trim(result)
}
fn compare(a: &[u32], b: &[u32]) -> Ordering {
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}
fn subtract(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut result = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for (index, limb) in a.iter().enumerate() {
        let mut value = i64::from(*limb) - borrow - i64::from(b.get(index).copied().unwrap_or(0));
        borrow = 0;
        if value < 0 {
            value += 1 << 32;
            borrow = 1;
        }
        result.push(value as u32);
    }
    trim(result)
}
