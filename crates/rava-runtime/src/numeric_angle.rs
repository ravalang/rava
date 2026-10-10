//! Finite atan2 with compensated arithmetic and an explicitly bounded series.
//! Design 118 replaces the double rounding in libm 0.2.16's quadrant reconstruction.
#[derive(Clone, Copy)]
struct Wide(f64, f64);
impl Wide {
    fn sum(a: f64, b: f64) -> Self {
        let high = a + b;
        let part = high - a;
        Self(high, (a - (high - part)) + (b - part))
    }
    fn add(self, other: Self) -> Self {
        let high = Self::sum(self.0, other.0);
        let low = Self::sum(self.1, other.1);
        let middle = Self::sum(high.1, low.0);
        let result = Self::sum(high.0, middle.0);
        Self::sum(result.0, result.1 + middle.1 + low.1)
    }
    fn negative(self) -> Self {
        Self(-self.0, -self.1)
    }
    fn subtract(self, other: Self) -> Self {
        self.add(other.negative())
    }
    fn multiply(self, other: Self) -> Self {
        let high = self.0 * other.0;
        let low = self.0.mul_add(other.0, -high) + self.0 * other.1 + self.1 * other.0;
        Self::sum(high, low)
    }
    fn divide(self, other: Self) -> Self {
        let q = self.0 / other.0;
        let remainder = self.subtract(other.multiply(Self(q, 0.0)));
        Self::sum(q, (remainder.0 + remainder.1) / other.0)
    }
}

pub(super) fn atan2(y: f64, x: f64) -> f64 {
    if !y.is_finite() || !x.is_finite() || y == 0.0 || x == 0.0 {
        return libm::atan2(y, x);
    }
    let (a, b, swap) = if y.abs() > x.abs() {
        (x.abs(), y.abs(), true)
    } else {
        (y.abs(), x.abs(), false)
    };
    let quotient = a / b;
    // Tiny ratios use correctly rounded binary64 division; the atan correction
    // is below 2^-1000 relative to the ratio and cannot cost one ulp.
    if quotient < f64::from_bits((1023_u64 - 500) << 52) {
        return libm::atan2(y, x);
    }
    // Exact common rescaling makes the ratio residual normal, including when
    // both original coordinates are small subnormal values.
    let (_, exponent) = libm::frexp(b);
    let a = libm::scalbn(a, -exponent);
    let b = libm::scalbn(b, -exponent);
    let quotient = a / b;
    // FMA recovers the residual of the normalized ratio without product splitting.
    let ratio = Wide::sum(quotient, (-quotient).mul_add(b, a) / b);
    let pi = Wide(
        f64::from_bits(0x4009_21fb_5444_2d18),
        f64::from_bits(0x3ca1_a626_3314_5c07),
    );
    let one = Wide(1.0, 0.0);
    let reduce = ratio.0 > 0.41421356237309503;
    let t = if reduce {
        ratio.subtract(one).divide(ratio.add(one))
    } else {
        ratio
    };
    let square = t.multiply(t).negative();
    let mut power = t;
    let mut sum = t;
    for k in 1..50 {
        power = power.multiply(square);
        sum = sum.add(power.divide(Wide((2 * k + 1) as f64, 0.0)));
    }
    if reduce {
        sum = pi.multiply(Wide(0.25, 0.0)).add(sum);
    }
    if swap {
        sum = pi.multiply(Wide(0.5, 0.0)).subtract(sum);
    }
    if x.is_sign_negative() {
        sum = pi.subtract(sum);
    }
    if y.is_sign_negative() {
        sum = sum.negative();
    }
    sum.0 + sum.1
}
