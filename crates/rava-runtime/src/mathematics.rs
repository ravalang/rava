//! Exact arithmetic and deterministic binary64 kernels (Designs 71 and 118).
use super::*;
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};

pub(super) fn canonical_float(value: f64) -> f64 {
    if value.is_nan() {
        f64::from_bits(0x7ff8_0000_0000_0000)
    } else {
        value
    }
}

pub(super) fn rounded_integer(value: &BigRational, mode: usize) -> Result<BigInt, RuntimeError> {
    let (q, rem) = value.numer().div_rem(value.denom());
    let negative = value.is_negative();
    let change = match mode {
        0 => false,
        1 => negative && !rem.is_zero(),
        2 => !negative && !rem.is_zero(),
        3 => {
            let twice = rem.abs() << 1;
            twice > *value.denom() || twice == *value.denom() && q.is_odd()
        }
        _ => return Err(RuntimeError::InvalidKind),
    };
    Ok(if change {
        q + if negative { -1 } else { 1 }
    } else {
        q
    })
}

impl Runtime {
    /// Cancellation checkpoints are independent of instruction/constructor ticks.
    pub(super) fn numeric_poll(&self) -> Result<(), RuntimeError> {
        if self
            .execution_cancellation
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
            || self
                .task_context
                .as_ref()
                .is_some_and(|context| context.cancellation().is_cancelled())
        {
            Err(RuntimeError::TaskCancelled)
        } else {
            Ok(())
        }
    }
    pub(super) fn numeric_bits(&self, bits: u64) -> Result<(), RuntimeError> {
        if bits > self.limits.bits {
            Err(RuntimeError::budget(
                "integer bit length",
                self.limits.bits,
                Some(bits),
            ))
        } else {
            Ok(())
        }
    }
    /// Reserve conservative space for simultaneously live big-integer temporaries.
    pub(super) fn numeric_scratch(&mut self, bits: u64, count: usize) -> Result<(), RuntimeError> {
        let bytes = bits.div_ceil(8).saturating_mul(2).saturating_add(128);
        let bytes = usize::try_from(bytes).map_err(|_| {
            RuntimeError::budget(
                "collection temporary bytes",
                self.heap_budget as u64,
                Some(bytes),
            )
        })?;
        self.temporary(count, bytes)
    }
    pub(super) fn numeric_rational(&self, value: &BigRational) -> Result<(), RuntimeError> {
        self.numeric_bits(value.numer().bits().max(value.denom().bits()))
    }
    fn numeric_product(&self, a: &BigInt, b: &BigInt) -> Result<BigInt, RuntimeError> {
        self.numeric_poll()?;
        let bits = a.bits().saturating_add(b.bits());
        if !a.is_zero() && !b.is_zero() && bits > self.limits.bits.saturating_add(1) {
            return Err(RuntimeError::budget(
                "integer multiplication work bits",
                self.limits.bits.saturating_add(1),
                Some(bits),
            ));
        }
        let product = a * b;
        self.numeric_bits(product.bits())?;
        Ok(product)
    }
    fn numeric_gcd(&self, mut a: BigInt, mut b: BigInt) -> Result<BigInt, RuntimeError> {
        while !b.is_zero() {
            self.numeric_poll()?;
            let rem = a % &b;
            a = b;
            b = rem;
        }
        Ok(a.abs())
    }
    fn power_preflight(
        &self,
        base_bits: u64,
        exponent: &num_bigint::BigUint,
    ) -> Result<(), RuntimeError> {
        if base_bits <= 1 || exponent.is_zero() {
            return Ok(());
        }
        let count = exponent.to_u64();
        let maximum = self.limits.bits.saturating_sub(1) / (base_bits - 1);
        if count.is_none_or(|n| n > maximum) {
            let observed = count
                .and_then(|n| n.checked_mul(base_bits - 1))
                .and_then(|n| n.checked_add(1));
            return Err(RuntimeError::budget(
                "integer bit length",
                self.limits.bits,
                observed,
            ));
        }
        Ok(())
    }
    fn numeric_power(
        &self,
        base: &BigInt,
        exponent: &num_bigint::BigUint,
    ) -> Result<BigInt, RuntimeError> {
        self.numeric_poll()?;
        if exponent.is_zero() {
            return Ok(BigInt::one());
        }
        if base.is_zero() || base.is_one() {
            return Ok(base.clone());
        }
        if *base == BigInt::from(-1) {
            return Ok(if exponent.is_odd() {
                base.clone()
            } else {
                BigInt::one()
            });
        }
        self.power_preflight(base.bits(), exponent)?;
        let mut exponent = exponent.clone();
        let mut factor = base.clone();
        let mut result = BigInt::one();
        while !exponent.is_zero() {
            if exponent.is_odd() {
                result = self.numeric_product(&result, &factor)?;
            }
            exponent >>= 1;
            if !exponent.is_zero() {
                factor = self.numeric_product(&factor, &factor)?;
            }
        }
        Ok(result)
    }
    fn numeric_sqrt(&self, value: &BigInt) -> Result<BigInt, RuntimeError> {
        if value.is_negative() {
            return Err(RuntimeError::InvalidKind);
        }
        if value.is_zero() {
            return Ok(BigInt::zero());
        }
        let mut x = BigInt::one() << value.bits().div_ceil(2);
        loop {
            self.numeric_poll()?;
            let next = (&x + value / &x) >> 1;
            if next >= x {
                return Ok(x);
            }
            x = next;
        }
    }
    pub(super) fn mathematics_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::mathematics::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        self.numeric_poll()?;
        let (a, ak) = args.first().copied().unwrap_or((0, 2));
        let (b, bk) = args.get(1).copied().unwrap_or((0, 2));
        // Declared arithmetic failures precede scratch allocation.
        if code == 238 && self.get(b)?.is_zero()
            || code == 245 && self.get_number(a)?.is_zero() && self.get(b)?.is_negative()
        {
            return self.failed(out, "DivisionByZero");
        }
        // Numeric representations are already bounded at admission. Reserve their
        // work buffers before cloning or operating on them.
        if code <= 246 {
            let bits = match code {
                238..=240 => self.get(a)?.bits().max(self.get(b)?.bits()),
                241 => {
                    let exponent = self.get(self.rf(b, bk, 0)?)?;
                    let base = self.get(a)?;
                    self.power_preflight(base.bits(), exponent.magnitude())?;
                    exponent
                        .magnitude()
                        .to_u64()
                        .and_then(|e| e.checked_mul(base.bits()))
                        .unwrap_or(self.limits.bits)
                        .min(self.limits.bits)
                        .max(base.bits())
                        .min(if base.bits() <= 1 {
                            base.bits() + 1
                        } else {
                            self.limits.bits
                        })
                }
                242 => self.get(self.rf(a, ak, 0)?)?.bits().saturating_add(2),
                243..=246 => {
                    let n = self.get_number(a)?;
                    let bits = n.numer().bits().max(n.denom().bits());
                    if code == 245 {
                        let exponent = self.get(b)?.magnitude();
                        self.power_preflight(n.numer().bits(), exponent)?;
                        if bits <= 1 {
                            bits + 1
                        } else {
                            exponent
                                .to_u64()
                                .and_then(|e| e.checked_mul(bits))
                                .unwrap_or(self.limits.bits)
                                .min(self.limits.bits)
                                .max(bits)
                        }
                    } else {
                        bits
                    }
                }
                _ => unreachable!(),
            };
            self.numeric_scratch(bits.saturating_add(2), 8)?;
        }
        match code {
            238 => {
                let divisor = self.get(b)?;
                if divisor.is_zero() {
                    return self.failed(out, "DivisionByZero");
                }
                let dividend = self.get(a)?;
                let policy = self.variant(args[2].0, args[2].1)?.case;
                let (q, r) = match policy {
                    0 => dividend.div_rem(divisor),
                    1 => dividend.div_mod_floor(divisor),
                    2 => {
                        let (q, r) = dividend.div_mod_floor(divisor);
                        if r.is_negative() {
                            (q + 1, r + divisor.abs())
                        } else {
                            (q, r)
                        }
                    }
                    _ => return Err(RuntimeError::InvalidKind),
                };
                let q = self.allocate(q)?;
                let r = self.allocate(r)?;
                let value = self.build_record(self.payload_kind(out, 0)?, &[q, r])?;
                self.tagged(out, 0, value)
            }
            239 | 240 => {
                let a = self.get(a)?.abs();
                let b = self.get(b)?.abs();
                let value = if code == 240 && (a.is_zero() || b.is_zero()) {
                    BigInt::zero()
                } else {
                    let gcd = self.numeric_gcd(a.clone(), b.clone())?;
                    if code == 239 {
                        gcd
                    } else {
                        self.numeric_product(&(a / gcd), &b)?
                    }
                };
                self.wrapped_int(out, value)
            }
            241 => {
                let value =
                    self.numeric_power(self.get(a)?, self.get(self.rf(b, bk, 0)?)?.magnitude())?;
                self.allocate(value)
            }
            242 => {
                let value = self.numeric_sqrt(self.get(self.rf(a, ak, 0)?)?)?;
                self.wrapped_int(out, value)
            }
            243 => self.allocate(self.get_number(a)?.numer().clone()),
            244 => self.wrapped_int(out, self.get_number(a)?.denom().clone()),
            245 => {
                let base = self.get_number(a)?;
                let exponent = self.get(b)?;
                if base.is_zero() && exponent.is_negative() {
                    return self.failed(out, "DivisionByZero");
                }
                let n = self.numeric_power(base.numer(), exponent.magnitude())?;
                let d = self.numeric_power(base.denom(), exponent.magnitude())?;
                let value = if exponent.is_negative() {
                    if n.is_negative() {
                        BigRational::new_raw(-d, -n)
                    } else {
                        BigRational::new_raw(d, n)
                    }
                } else {
                    BigRational::new_raw(n, d)
                };
                // Powers of a canonical coprime pair are coprime; do not normalize again.
                let value = self.allocate_value(ManagedValue::Number(value))?;
                self.tagged(out, 0, value)
            }
            246 => {
                let mode = self.variant(b, bk)?.case;
                let value = rounded_integer(self.get_number(a)?, mode)?;
                self.allocate(value)
            }
            252 => {
                let a = self.float(a, ak)?;
                let b = self.float(b, bk)?;
                match a.partial_cmp(&b) {
                    None => self.new_variant(out, 1, 0, NO_PAYLOAD),
                    Some(order) => {
                        let case = match order {
                            std::cmp::Ordering::Less => 0,
                            std::cmp::Ordering::Equal => 1,
                            std::cmp::Ordering::Greater => 2,
                        };
                        let value =
                            self.new_variant(self.payload_kind(out, 0)?, case, 0, NO_PAYLOAD)?;
                        self.tagged(out, 0, value)
                    }
                }
            }
            253 => {
                let value = self.float(a, ak)?;
                if !value.is_finite() {
                    return self.failed(
                        out,
                        if value.is_nan() {
                            "NotANumber"
                        } else if value.is_sign_negative() {
                            "NegativeInfinity"
                        } else {
                            "PositiveInfinity"
                        },
                    );
                }
                self.numeric_scratch(1076, 4)?;
                let value = BigRational::from_float(value).ok_or(RuntimeError::InvalidKind)?;
                let value = self.allocate_value(ManagedValue::Number(value))?;
                self.tagged(out, 0, value)
            }
            _ => {
                let x = if code < 269 { self.float(a, ak)? } else { 0.0 };
                let y = if args.len() > 1 {
                    self.float(b, bk)?
                } else {
                    0.0
                };
                self.wrapped_float(out, float_function(code, x, y)?)
            }
        }
    }
}

pub(super) fn float_function(code: u32, x: f64, y: f64) -> Result<f64, RuntimeError> {
    let value = match code {
        247 => x - y,
        248 => x * y,
        249 => x / y,
        250 => f64::from_bits(x.to_bits() ^ (1 << 63)),
        251 => f64::from_bits(x.to_bits() & !(1 << 63)),
        254 => libm::sqrt(x),
        255 => libm::cbrt(x),
        256 => libm::exp(x),
        257 => libm::log(x),
        258 => libm::log2(x),
        259 => libm::log10(x),
        260 => libm::pow(x, y),
        261 => libm::sin(x),
        262 => libm::cos(x),
        263 => libm::tan(x),
        264 => libm::asin(x),
        265 => libm::acos(x),
        266 => libm::atan(x),
        267 => crate::numeric_angle::atan2(x, y),
        268 => libm::hypot(x, y),
        269 => f64::from_bits(0x4009_21fb_5444_2d18),
        270 => f64::from_bits(0x4005_bf0a_8b14_5769),
        _ => return Err(RuntimeError::InvalidKind),
    };

    Ok(if matches!(code, 250 | 251) {
        value
    } else {
        canonical_float(value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power_runtime() -> (Runtime, u32, u32) {
        use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};
        let mut r = Runtime::new(Limits::default());
        let nat = RECORD_KIND_BASE;
        let issue = VARIANT_KIND_BASE;
        let outcome = VARIANT_KIND_BASE + 1;
        let key = |name: &str| SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec![name.into()],
        };
        let form = |name: &str| InlineType::Named {
            declaration: key(name),
            arguments: vec![],
            opaque: false,
        };
        r.schema_begin(nat, 1).unwrap();
        for c in "Nat".chars() {
            r.schema_name(nat, None, c as u32).unwrap();
        }
        r.schema_field(nat, 0, 0).unwrap();
        for c in "value".chars() {
            r.schema_name(nat, Some(0), c as u32).unwrap();
        }
        r.variant_schema_begin(issue, 1).unwrap();
        for c in "ArithmeticIssue".chars() {
            r.variant_schema_name(issue, None, c as u32).unwrap();
        }
        r.variant_schema_case(issue, 0, NO_PAYLOAD).unwrap();
        for c in "DivisionByZero".chars() {
            r.variant_schema_name(issue, Some(0), c as u32).unwrap();
        }
        r.variant_schema_begin(outcome, 2).unwrap();
        for c in "PowerResult".chars() {
            r.variant_schema_name(outcome, None, c as u32).unwrap();
        }
        for (i, n, k) in [(0, "Perfect", 3), (1, "Imperfect", issue)] {
            r.variant_schema_case(outcome, i, k).unwrap();
            for c in n.chars() {
                r.variant_schema_name(outcome, Some(i), c as u32).unwrap();
            }
        }
        for (kind, name, role, args, forms) in [
            (nat, "Nat", 6, vec![], vec![]),
            (issue, "ArithmeticIssue", 0, vec![], vec![]),
            (
                outcome,
                "Outcome",
                2,
                vec![3, issue],
                vec![form("Number"), form("ArithmeticIssue")],
            ),
        ] {
            r.type_role(kind, role).unwrap();
            for c in name.chars() {
                r.type_label(kind, c as u32).unwrap();
            }
            r.type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: key(name),
                    arguments: args,
                    public: true,
                },
            )
            .unwrap();
            r.type_form(
                kind,
                InlineType::Named {
                    declaration: key(name),
                    arguments: forms,
                    opaque: false,
                },
                None,
            )
            .unwrap();
        }
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        (r, nat, outcome)
    }

    #[test]
    fn million_bit_exponents_use_borrowed_fast_paths_and_preflight_before_scratch() {
        let (mut r, nat, outcome) = power_runtime();
        let exponent = r.allocate(BigInt::one() << 999_999).unwrap();
        let natural = r.build_record(nat, &[exponent]).unwrap();
        let integer = r.allocate(BigInt::from(-1)).unwrap();
        let rational = r
            .allocate_number(BigRational::from_integer(BigInt::from(-1)))
            .unwrap();
        let two = r.allocate(BigInt::from(2)).unwrap();
        let original = r.get(exponent).unwrap().clone();
        r.heap_budget = r.charged_bytes + 2048;
        let result = r
            .collection(241, &[(integer, 0), (natural, nat)], 0)
            .unwrap();
        assert_eq!(*r.get(result).unwrap(), BigInt::one());
        let result = r
            .collection(245, &[(rational, 3), (exponent, 0)], outcome)
            .unwrap();
        let payload = r.variant_payload(result, outcome, 0, 3).unwrap();
        assert_eq!(*r.get_number(payload).unwrap(), BigRational::one());
        // The infeasible nontrivial base refuses without copying the million-bit exponent.
        let live = r.live_values();
        assert!(matches!(
            r.collection(241, &[(two, 0), (natural, nat)], 0),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "integer bit length",
                ..
            }))
        ));
        assert_eq!(r.live_values(), live);
        assert_eq!(r.collection_temporary, 0);
        assert_eq!(*r.get(exponent).unwrap(), original);
        r.heap_budget = r.charged_bytes + 1;
        assert!(matches!(
            r.collection(245, &[(rational, 3), (exponent, 0)], outcome),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "collection temporary bytes",
                ..
            }))
        ));
        assert_eq!(r.collection_temporary, 0);
    }

    #[test]
    fn power_fast_bases_and_component_failure_precedence_use_public_kernels() {
        let (mut r, nat, outcome) = power_runtime();
        let exponent = r.allocate(BigInt::one() << 999_999).unwrap();
        let natural = r.build_record(nat, &[exponent]).unwrap();
        for base in [0, 1, -1] {
            r.heap_budget = 64 * 1024 * 1024;
            let integer = r.allocate(BigInt::from(base)).unwrap();
            let rational = r
                .allocate_number(BigRational::from_integer(BigInt::from(base)))
                .unwrap();
            r.heap_budget = r.charged_bytes + 2048;
            let result = r
                .collection(241, &[(integer, 0), (natural, nat)], 0)
                .unwrap();
            assert_eq!(*r.get(result).unwrap(), BigInt::from(i32::from(base != 0)));
            r.heap_budget = r.charged_bytes + 2048;
            let result = r
                .collection(245, &[(rational, 3), (exponent, 0)], outcome)
                .unwrap();
            let payload = r.variant_payload(result, outcome, 0, 3).unwrap();
            assert_eq!(
                *r.get_number(payload).unwrap(),
                BigRational::from_integer(BigInt::from(i32::from(base != 0)))
            );
            assert_eq!(r.collection_temporary, 0);
        }
        let (mut r, _, outcome) = power_runtime();
        r.limits.bits = 16;
        let base = r
            .allocate_number(BigRational::new(BigInt::from(3), BigInt::from(256)))
            .unwrap();
        let exponent = r.allocate(BigInt::from(12)).unwrap();
        let live = r.live_values();
        assert!(matches!(
            r.collection(245, &[(base, 3), (exponent, 0)], outcome),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "integer multiplication work bits",
                maximum: Some(17),
                ..
            }))
        ));
        assert_eq!(r.live_values(), live);
        assert_eq!(r.collection_temporary, 0);
    }

    #[test]
    fn arithmetic_loops_poll_cancellation_without_constructor_ticks() {
        let token = rava_host::transport::Cancellation::default();
        let mut r = Runtime::new(Limits::default());
        r.set_execution_cancellation(token.clone()).unwrap();
        let (mut a, mut b) = (BigInt::one(), BigInt::one());
        for _ in 0..30000 {
            let next = &a + &b;
            a = b;
            b = next;
        }
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                token.cancel();
            });
            assert_eq!(r.numeric_gcd(a, b), Err(RuntimeError::TaskCancelled));
        });
        assert_eq!(r.steps, 0);
    }

    #[test]
    fn float_functions_meet_the_retained_independent_oracle() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/verification/fixtures/float64-functions.json");
        let fixture: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(fixture["random_cases_per_function"], 20000);
        assert_eq!(fixture["oracle"]["version"], "4.2.2");
        let bits = |v: &serde_json::Value| u64::from_str_radix(v.as_str().unwrap(), 16).unwrap();
        let mut counts = [0; 15];
        let mut maxima = [0.0_f64; 15];
        for row in fixture["cases"].as_array().unwrap() {
            let code = row[0].as_u64().unwrap() as u32;
            let inputs = row[1].as_array().unwrap();
            let x = f64::from_bits(bits(&inputs[0]));
            let y = f64::from_bits(bits(inputs.get(1).unwrap_or(&inputs[0])));
            let actual = float_function(code, x, y).unwrap().to_bits();
            let allowed = row[3].as_array().unwrap();
            let found = allowed.iter().find(|pair| bits(&pair[0]) == actual);
            assert!(
                found.is_some(),
                "code {code}, inputs {inputs:?}, expected {}, actual {actual:016x}, accepted {allowed:?}",
                row[2]
            );
            let bound = found.unwrap()[1].as_f64();
            if let Some(bound) = bound {
                assert!(bound <= if matches!(code, 254 | 255) { 0.5 } else { 1.0 });
            }
            if matches!(code, 254 | 255) {
                assert_eq!(actual, bits(&row[2]));
            }
            counts[(code - 254) as usize] += 1;
            maxima[(code - 254) as usize] = maxima[(code - 254) as usize].max(bound.unwrap_or(0.0));
        }
        for (i, count) in counts.iter().enumerate() {
            assert!(*count >= 20000);
            eprintln!(
                "operation {}: {} cases, certified error <= {} ulp",
                i + 254,
                count,
                maxima[i]
            );
        }
    }

    #[test]
    fn integer_algorithms_cover_signs_extremes_and_budget_boundaries() {
        let runtime = Runtime::new(Limits::default());
        for a in -24..=24 {
            for b in -24..=24 {
                let (a, b) = (BigInt::from(a), BigInt::from(b));
                assert_eq!(
                    runtime.numeric_gcd(a.clone(), b.clone()).unwrap(),
                    a.gcd(&b)
                );
            }
        }
        for n in 0..=1024 {
            let n = BigInt::from(n);
            let root = runtime.numeric_sqrt(&n).unwrap();
            assert!(&root * &root <= n && (&root + 1) * (&root + 1) > n);
        }
        let huge = BigInt::one() << 1000usize;
        assert_eq!(
            runtime
                .numeric_power(&BigInt::from(-1), huge.magnitude())
                .unwrap(),
            BigInt::one()
        );
        assert_eq!(
            runtime
                .numeric_power(&BigInt::zero(), BigInt::zero().magnitude())
                .unwrap(),
            BigInt::one()
        );
        let runtime = Runtime::new(Limits {
            bits: 16,
            ..Limits::default()
        });
        assert_eq!(
            runtime
                .numeric_power(&BigInt::from(2), BigInt::from(15).magnitude())
                .unwrap(),
            BigInt::from(32768)
        );
        assert!(matches!(
            runtime.numeric_power(&BigInt::from(2), BigInt::from(16).magnitude()),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "integer bit length",
                maximum: Some(16),
                ..
            }))
        ));
        assert!(matches!(
            runtime.numeric_power(&BigInt::from(3), BigInt::from(12).magnitude()),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "integer multiplication work bits",
                maximum: Some(17),
                ..
            }))
        ));
    }

    #[test]
    fn binary64_sign_operations_preserve_nan_payload_and_signed_zero() {
        let nan = f64::from_bits(0xfff8_0000_0000_0042);
        assert_eq!(
            float_function(250, nan, 0.0).unwrap().to_bits(),
            0x7ff8_0000_0000_0042
        );
        assert_eq!(
            float_function(251, nan, 0.0).unwrap().to_bits(),
            0x7ff8_0000_0000_0042
        );
        assert_eq!(
            float_function(250, 0.0, 0.0).unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(
            float_function(249, 0.0, 0.0).unwrap().to_bits(),
            0x7ff8_0000_0000_0000
        );
    }
}
