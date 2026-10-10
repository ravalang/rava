//! The Rava value witness adapter (Design 111): one implementation of each
//! value-v1 representation, which every qualification run and every
//! engine-parity test uses. Exact arithmetic goes through num-bigint, which
//! the adapter SDK closure already vendors for the runtime.
use num_bigint::{BigInt, Sign};
use num_integer::Integer as _;
use rava_adapter_bindings_witness::{
    AdapterOperations, op_000000, op_000001, op_000002, op_000003, op_000004, op_000005,
    op_000006, op_000007, op_000008,
    sdk::{AdapterFault, Bytes, CallContext, Integer, Natural, Rational, Value},
    types::{Type0, Type1, Type2, Type3, Type4},
};

pub struct Witness;
pub type Implementation = Witness;

fn big(value: &Integer) -> BigInt {
    BigInt::new(
        if value.is_negative() {
            Sign::Minus
        } else {
            Sign::Plus
        },
        value.limbs().to_vec(),
    )
}

fn exact(value: &BigInt) -> Integer {
    let (sign, limbs) = value.to_u32_digits();
    Integer::from_limbs(sign == Sign::Minus, limbs).expect("num-bigint digits are canonical")
}

/// The rational numerator / denominator in lowest terms.
fn rational(numerator: BigInt, denominator: BigInt) -> Result<Rational, AdapterFault> {
    let divisor = numerator.gcd(&denominator);
    let (mut numerator, mut denominator) = (numerator / &divisor, denominator / &divisor);
    if denominator.sign() == Sign::Minus {
        numerator = -numerator;
        denominator = -denominator;
    }
    let denominator =
        Natural::new(exact(&denominator)).ok_or(AdapterFault::implementation("number"))?;
    Rational::new(exact(&numerator), denominator).ok_or(AdapterFault::implementation("number"))
}

fn product(left: &Rational, right: &Rational) -> Result<Rational, AdapterFault> {
    rational(
        big(left.numerator()) * big(right.numerator()),
        big(left.denominator().integer()) * big(right.denominator().integer()),
    )
}

impl AdapterOperations for Witness {
    /// apply-adjustment: run the callback on the value and then on its
    /// result, two invocations in order; a refusal stops the second.
    fn op_000000(
        context: &mut CallContext<'_>,
        arg_0: op_000000::Argument0,
        arg_1: op_000000::Argument1<'_>,
    ) -> Result<op_000000::Output, AdapterFault> {
        context.checkpoint(1)?;
        match arg_1.invoke(context, vec![Value::Int(arg_0)])? {
            Type0::Case0(first) => {
                context.checkpoint(1)?;
                arg_1.invoke(context, vec![Value::Int(first)])
            }
            refused => Ok(refused),
        }
    }

    /// area: zero for a point, the side squared, or width times height.
    fn op_000001(
        context: &mut CallContext<'_>,
        arg_0: op_000001::Argument0,
    ) -> Result<op_000001::Output, AdapterFault> {
        context.checkpoint(1)?;
        match arg_0 {
            Type2::Case0 => Ok(Rational::from_integer(Integer::zero())),
            Type2::Case1(side) => product(&side, &side),
            Type2::Case2((width, height)) => product(&width, &height),
        }
    }

    /// describe: the count, position and flag in one String.
    fn op_000002(
        context: &mut CallContext<'_>,
        arg_0: op_000002::Argument0,
        arg_1: op_000002::Argument1,
        arg_2: op_000002::Argument2,
    ) -> Result<op_000002::Output, AdapterFault> {
        context.checkpoint(1)?;
        Ok(format!(
            "{} at {} ({})",
            big(arg_0.integer()),
            big(arg_1.natural().integer()),
            if arg_2 { "yes" } else { "no" }
        ))
    }

    /// fault-exhaust: spend work until the operation's budget is gone, so
    /// both engines report the same execution fault.
    fn op_000003(
        context: &mut CallContext<'_>,
        _arg_0: op_000003::Argument0,
    ) -> Result<op_000003::Output, AdapterFault> {
        loop {
            context.checkpoint(1)?;
        }
    }

    /// fault-panic: panic; the generated boundary turns it into an execution
    /// fault and discards the call.
    fn op_000004(
        _context: &mut CallContext<'_>,
        _arg_0: op_000004::Argument0,
    ) -> Result<op_000004::Output, AdapterFault> {
        panic!("the witness fault operation panics")
    }

    /// prepare-reading: an empty label first, then a nonpositive value.
    fn op_000005(
        context: &mut CallContext<'_>,
        arg_0: op_000005::Argument0,
        arg_1: op_000005::Argument1,
    ) -> Result<op_000005::Output, AdapterFault> {
        context.checkpoint(1)?;
        Ok(if arg_1.is_empty() {
            Type3::Case1(Type1::Case0)
        } else if arg_0.is_negative() || arg_0.is_zero() {
            Type3::Case1(Type1::Case1)
        } else {
            Type3::Case0(Type4 {
                field_0: arg_0,
                field_1: arg_1,
            })
        })
    }

    /// reversed: the bytes in reverse order.
    fn op_000006(
        context: &mut CallContext<'_>,
        arg_0: op_000006::Argument0,
    ) -> Result<op_000006::Output, AdapterFault> {
        context.checkpoint(1)?;
        let mut bytes = arg_0.into_vec();
        bytes.reverse();
        Ok(Bytes::new(bytes))
    }

    /// scaled: the exact product of a Number and an Int.
    fn op_000007(
        context: &mut CallContext<'_>,
        arg_0: op_000007::Argument0,
        arg_1: op_000007::Argument1,
    ) -> Result<op_000007::Output, AdapterFault> {
        context.checkpoint(1)?;
        rational(
            big(arg_0.numerator()) * big(&arg_1),
            big(arg_0.denominator().integer()),
        )
    }

    /// total: the exact sum; one unit of work per element.
    fn op_000008(
        context: &mut CallContext<'_>,
        arg_0: op_000008::Argument0,
    ) -> Result<op_000008::Output, AdapterFault> {
        context.checkpoint(arg_0.len() as u64)?;
        Ok(exact(&arg_0.iter().map(big).sum::<BigInt>()))
    }
}

