//! Approximate reductions with explicit ordering, arithmetic and memory accounting.
use super::*;
use crate::mathematics::{canonical_float, rounded_integer};
use num_traits::{One, ToPrimitive, Zero};

impl Runtime {
    fn float_total(
        &self,
        values: &[u64],
        kind: u32,
        mean: Option<f64>,
    ) -> Result<f64, RuntimeError> {
        let mut sum = 0.0_f64;
        let mut correction = 0.0_f64;
        for value in values {
            self.numeric_poll()?;
            let x = self.float(*value, kind)?;
            let x = mean.map_or(x, |m| {
                let d = x - m;
                d * d
            });
            let next = sum + x;
            if next.is_finite() {
                correction += if sum.abs() >= x.abs() {
                    (sum - next) + x
                } else {
                    (x - next) + sum
                };
            } else {
                correction = 0.0;
            }
            sum = next;
        }
        Ok(canonical_float(if sum.is_finite() {
            sum + correction
        } else {
            sum
        }))
    }
    /// Stable bottom-up merge of handles, with one explicitly admitted scratch
    /// vector. Equal values (including both signs of zero) retain input order.
    fn sort_floats(&mut self, values: &mut [u64], kind: u32) -> Result<(), RuntimeError> {
        if values.len() < 2 {
            return Ok(());
        }
        let mut scratch = self.vector(values.len())?;
        scratch.resize(values.len(), 0_u64);
        let mut width = 1usize;
        while width < values.len() {
            for start in (0..values.len()).step_by(width.saturating_mul(2)) {
                let mid = start.saturating_add(width).min(values.len());
                let end = mid.saturating_add(width).min(values.len());
                let (mut i, mut j) = (start, mid);
                for slot in &mut scratch[start..end] {
                    self.numeric_poll()?;
                    let left = j == end
                        || i < mid
                            && self.float(values[i], kind)? <= self.float(values[j], kind)?;
                    *slot = if left {
                        let x = values[i];
                        i += 1;
                        x
                    } else {
                        let x = values[j];
                        j += 1;
                        x
                    };
                }
            }
            values.copy_from_slice(&scratch);
            width = width.saturating_mul(2);
        }
        Ok(())
    }
    fn float_interpolate(
        &mut self,
        low: f64,
        high: f64,
        fraction: &BigRational,
    ) -> Result<f64, RuntimeError> {
        if fraction.is_zero() {
            return Ok(low);
        }
        if fraction.is_one() {
            return Ok(high);
        }
        if !low.is_finite() || !high.is_finite() {
            return Ok(canonical_float(low + high));
        }
        self.numeric_poll()?;
        let a = BigRational::from_float(low).ok_or(RuntimeError::InvalidKind)?;
        let b = BigRational::from_float(high).ok_or(RuntimeError::InvalidKind)?;
        self.numeric_rational(&a)?;
        self.numeric_rational(&b)?;
        let complement = BigRational::one() - fraction;
        self.numeric_rational(&complement)?;
        let a = a * complement;
        self.numeric_rational(&a)?;
        let b = b * fraction;
        self.numeric_rational(&b)?;
        let result = a + b;
        self.numeric_rational(&result)?;
        result.to_f64().ok_or(RuntimeError::InvalidKind)
    }
    pub(super) fn statistics_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::statistics::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        self.numeric_poll()?;
        let (input, list_kind) = args[0];
        let (_, float_kind) = self.list_shape(list_kind)?;
        if code == 276 {
            let point = self.get_number(args[1].0)?;
            if point < &BigRational::zero() || point > &BigRational::one() {
                return self.failed(out, "PointOutsideUnitInterval");
            }
        }
        let mut values = self.list_values(input, list_kind)?;
        let option_kind = if code == 276 {
            self.payload_kind(out, 0)?
        } else {
            out
        };
        let sample = matches!(code, 273 | 274) && self.variant(args[1].0, args[1].1)?.case == 1;
        if code != 271 && (values.is_empty() || sample && values.len() == 1) {
            let absent = self.new_variant(option_kind, 1, 0, NO_PAYLOAD)?;
            return if code == 276 {
                self.tagged(out, 0, absent)
            } else {
                Ok(absent)
            };
        }
        let mut nan = false;
        for value in &values {
            self.numeric_poll()?;
            if self.float(*value, float_kind)?.is_nan() {
                nan = true;
                break;
            }
        }
        let result = if nan {
            f64::NAN
        } else {
            match code {
                271 => self.float_total(&values, float_kind, None)?,
                272 => self.float_total(&values, float_kind, None)? / (values.len() as f64),
                273 | 274 => {
                    let mean = self.float_total(&values, float_kind, None)? / (values.len() as f64);
                    let variance = self.float_total(&values, float_kind, Some(mean))?
                        / ((values.len() - usize::from(sample)) as f64);
                    if code == 274 {
                        libm::sqrt(variance)
                    } else {
                        variance
                    }
                }
                275 | 276 => {
                    self.sort_floats(&mut values, float_kind)?;
                    if code == 275 {
                        let high = self.float(values[values.len() / 2], float_kind)?;
                        if values.len() % 2 == 1 {
                            high
                        } else {
                            self.numeric_scratch(2154, 12)?;
                            let low = self.float(values[values.len() / 2 - 1], float_kind)?;
                            self.float_interpolate(
                                low,
                                high,
                                &BigRational::new(BigInt::one(), BigInt::from(2)),
                            )?
                        }
                    } else {
                        let point = self.get_number(args[1].0)?;
                        let bits = point.numer().bits().max(point.denom().bits());
                        self.numeric_scratch(
                            bits.saturating_add(2154).saturating_add(usize::BITS as u64),
                            12,
                        )?;
                        let point = self.get_number(args[1].0)?.clone();
                        let policy = self.variant(args[2].0, args[2].1)?.case;
                        let factor = if policy == 3 {
                            values.len()
                        } else {
                            values.len() - 1
                        };
                        let position = BigRational::from_integer(BigInt::from(factor)) * point;
                        self.numeric_rational(&position)?;
                        let floor = rounded_integer(&position, 0)?;
                        let fraction = &position - BigRational::from_integer(floor.clone());
                        self.numeric_rational(&fraction)?;
                        let lower = floor.to_usize().ok_or(RuntimeError::InvalidKind)?;
                        let higher = lower + usize::from(!fraction.is_zero());
                        let index = match policy {
                            0 | 1 => lower,
                            2 => higher,
                            3 => higher.saturating_sub(1),
                            _ => return Err(RuntimeError::InvalidKind),
                        };
                        let low = self.float(
                            *values.get(index).ok_or(RuntimeError::InvalidKind)?,
                            float_kind,
                        )?;
                        if policy == 0 && !fraction.is_zero() {
                            let high = self.float(
                                *values.get(higher).ok_or(RuntimeError::InvalidKind)?,
                                float_kind,
                            )?;
                            self.float_interpolate(low, high, &fraction)?
                        } else {
                            low
                        }
                    }
                }
                277 | 278 => {
                    let mut best = self.float(values[0], float_kind)?;
                    for value in &values[1..] {
                        self.numeric_poll()?;
                        let value = self.float(*value, float_kind)?;
                        if code == 277 && value < best || code == 278 && value > best {
                            best = value;
                        }
                    }
                    best
                }
                _ => return Err(RuntimeError::InvalidKind),
            }
        };
        let kind = if code == 271 {
            out
        } else {
            self.payload_kind(option_kind, 0)?
        };
        let value = self.wrapped_float(kind, canonical_float(result))?;
        if code == 271 {
            return Ok(value);
        }
        let present = self.tagged(option_kind, 0, value)?;
        if code == 276 {
            self.tagged(out, 0, present)
        } else {
            Ok(present)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn floats() -> (Runtime, u32, rava_host::transport::Cancellation) {
        use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};
        let mut r = Runtime::new(Limits::default());
        let token = rava_host::transport::Cancellation::default();
        r.set_execution_cancellation(token.clone()).unwrap();
        let kind = RECORD_KIND_BASE;
        r.schema_begin(kind, 1).unwrap();
        for c in "Float64".chars() {
            r.schema_name(kind, None, c as u32).unwrap();
        }
        r.schema_field(kind, 0, 0).unwrap();
        for c in "_storage".chars() {
            r.schema_name(kind, Some(0), c as u32).unwrap();
        }
        r.type_role(kind, 33).unwrap();
        for c in "Float64".chars() {
            r.type_label(kind, c as u32).unwrap();
        }
        let declaration = SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec!["Float64".into()],
        };
        r.type_nominal(
            kind,
            rava_core::NominalIdentity {
                declaration: declaration.clone(),
                arguments: vec![],
                public: false,
            },
        )
        .unwrap();
        r.type_form(
            kind,
            InlineType::Named {
                declaration,
                arguments: vec![],
                opaque: true,
            },
            None,
        )
        .unwrap();
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        (r, kind, token)
    }
    #[test]
    fn stable_float_sort_admits_scratch_and_restores_accounting_on_failure() {
        let (mut r, kind, _) = floats();
        let mut values = [3.0, -0.0, 0.0, -1.0, 3.0]
            .into_iter()
            .map(|f| r.wrapped_float(kind, f).unwrap())
            .collect::<Vec<_>>();
        let original = values.clone();
        let live = r.live_values();
        r.heap_budget = r.charged_bytes + values.len() * 8 - 1;
        let result = r.collection_transaction(|r| {
            r.sort_floats(&mut values, kind)?;
            Ok(0)
        });
        assert!(matches!(
            result,
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "collection temporary bytes",
                ..
            }))
        ));
        assert_eq!(values, original);
        assert_eq!(r.collection_temporary, 0);
        assert_eq!(r.live_values(), live);
        r.heap_budget += 1;
        r.collection_transaction(|r| {
            r.sort_floats(&mut values, kind)?;
            Ok(0)
        })
        .unwrap();
        assert_eq!(
            values,
            [
                original[3],
                original[1],
                original[2],
                original[0],
                original[4]
            ]
        );
        assert_eq!(r.collection_temporary, 0);
        assert_eq!(r.live_values(), live);
    }
    #[test]
    fn reductions_and_sort_poll_after_input_traversal() {
        let (mut r, kind, token) = floats();
        let mut values = [3.0, 2.0, 1.0]
            .into_iter()
            .map(|f| r.wrapped_float(kind, f).unwrap())
            .collect::<Vec<_>>();
        let steps = r.steps;
        let live = r.live_values();
        token.cancel();
        assert_eq!(
            r.float_total(&values, kind, None),
            Err(RuntimeError::TaskCancelled)
        );
        assert_eq!(
            r.collection_transaction(|r| {
                r.sort_floats(&mut values, kind)?;
                Ok(0)
            }),
            Err(RuntimeError::TaskCancelled)
        );
        assert_eq!(r.steps, steps);
        assert_eq!(r.live_values(), live);
        assert_eq!(r.collection_temporary, 0);
    }
    #[test]
    fn summation_and_interpolation_handle_overflow_and_cancelled_values() {
        let (mut r, kind, _) = floats();
        for (input, expected) in [
            ([1e16, 1.0, -1e16], 1.0),
            ([f64::MAX, f64::MAX, 0.0], f64::INFINITY),
            ([f64::INFINITY, f64::NEG_INFINITY, 0.0], f64::NAN),
        ] {
            let values = input
                .into_iter()
                .map(|v| r.wrapped_float(kind, v).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(
                canonical_float(r.float_total(&values, kind, None).unwrap()).to_bits(),
                canonical_float(expected).to_bits()
            );
        }
        let half = BigRational::new(BigInt::one(), BigInt::from(2));
        assert_eq!(
            r.float_interpolate(f64::MAX, f64::MAX, &half).unwrap(),
            f64::MAX
        );
        assert_eq!(
            r.float_interpolate(-f64::MAX, f64::MAX, &half).unwrap(),
            0.0
        );
        assert_eq!(
            r.float_interpolate(0.0, f64::from_bits(1), &half)
                .unwrap()
                .to_bits(),
            0
        );
    }
}
