//! Closed nominal variants and branch-sensitive payload verification.
use super::*;
use crate::verification::Check as V;
use std::collections::{BTreeMap, VecDeque};

pub const VARIANT_KIND_BASE: u32 = 4096;
pub const MAX_VARIANT_TYPES: usize = 1024;
pub const MAX_VARIANT_CASES: usize = 128;
pub const MAX_TOTAL_VARIANT_CASES: usize = 16_384;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VariantId(pub usize);
#[derive(Clone, Debug)]
pub struct VariantCase {
    pub name: String,
    pub payload: Option<Type>,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct VariantType {
    pub name: String,
    pub cases: Vec<VariantCase>,
    pub span: Span,
}
pub fn valid_data_type(ty: Type, records: &[RecordType], variants: &[VariantType]) -> bool {
    match ty {
        Type::Variant(id) => id.0 < variants.len(),
        _ => records::valid_type(ty, records),
    }
}
pub fn data_type_name<'a>(
    ty: Type,
    records: &'a [RecordType],
    variants: &'a [VariantType],
) -> &'a str {
    match ty {
        Type::Variant(id) => variants
            .get(id.0)
            .map_or("unknown variant", |v| v.name.as_str()),
        _ => records::type_name(ty, records),
    }
}
pub fn supports_order(ty: Type, variants: &[VariantType]) -> bool {
    match ty {
        Type::Int | Type::Number | Type::String => true,
        Type::Variant(id) => variants
            .get(id.0)
            .is_some_and(|v| v.cases.iter().all(|c| c.payload.is_none())),
        _ => false,
    }
}
pub fn verify_variant_types(
    records: &[RecordType],
    variants: &[VariantType],
) -> Result<(), VerificationError> {
    verify_variant_structure(records, variants, false)
}
pub(super) fn verify_variant_structure(
    records: &[RecordType],
    variants: &[VariantType],
    validated_sources: bool,
) -> Result<(), VerificationError> {
    if variants.len() > MAX_VARIANT_TYPES {
        return Err(err(V::VariantTypeBudgetExceeded).budget(
            "variant types",
            MAX_VARIANT_TYPES,
            variants.len(),
        ));
    }
    let mut names: BTreeSet<&str> = records.iter().map(|r| r.name.as_str()).collect();
    let mut total = 0usize;
    let mut bytes = 0usize;
    for variant in variants {
        if !valid_qualified_type_name(&variant.name)
            || records::reserved_type_name(&variant.name)
            || !names.insert(&variant.name)
        {
            return Err(err(V::InvalidReservedOrDuplicateVariantName)
                .at(variant.span)
                .subject(variant.name.clone()));
        }
        if variant.name.len() > MAX_RECORD_NAME
            || variant.cases.is_empty()
            || variant.cases.len() > MAX_VARIANT_CASES
        {
            return Err(err(V::VariantLayoutDimensionsExceeded)
                .at(variant.span)
                .subject(variant.name.clone()));
        }
        total = total.saturating_add(variant.cases.len());
        bytes = bytes.saturating_add(128 + variant.name.len() + variant.cases.len() * 64);
        let mut cases = BTreeSet::new();
        for case in &variant.cases {
            if !valid_record_name(&case.name)
                || case.name.len() > MAX_RECORD_NAME
                || !cases.insert(&case.name)
            {
                return Err(err(V::InvalidOrDuplicateVariantCaseName)
                    .at(case.span)
                    .subject(format!("{}.{}", variant.name, case.name)));
            }
            if case
                .payload
                .is_some_and(|t| !valid_data_type(t, records, variants))
            {
                return Err(err(V::UnknownVariantPayloadType)
                    .at(case.span)
                    .subject(format!("{}.{}", variant.name, case.name)));
            }
            if !validated_sources
                && (case.span.file() != variant.span.file()
                    || case.span.revision() != variant.span.revision())
            {
                return Err(err(V::VariantCaseBelongsToAnotherSourceRevision)
                    .at(case.span)
                    .subject(format!("{}.{}", variant.name, case.name)));
            }
            bytes = bytes.saturating_add(case.name.len());
        }
    }
    if total > MAX_TOTAL_VARIANT_CASES {
        return Err(err(V::VariantSchemaBudgetExceeded).budget(
            "variant cases",
            MAX_TOTAL_VARIANT_CASES,
            total,
        ));
    }
    if bytes > MAX_SCHEMA_BYTES {
        return Err(err(V::VariantSchemaBudgetExceeded).budget(
            "variant schema bytes",
            MAX_SCHEMA_BYTES,
            bytes,
        ));
    }
    Ok(())
}

// Each fact is a set of possible case indices. Missing entries mean every case.
type Facts = BTreeMap<Register, u128>;
fn full(ty: Type, variants: &[VariantType]) -> u128 {
    let Type::Variant(id) = ty else {
        return 0;
    };
    let n = variants[id.0].cases.len();
    if n == 128 {
        u128::MAX
    } else {
        (1u128 << n) - 1
    }
}
fn possible(facts: &Facts, r: Register, f: &Function, variants: &[VariantType]) -> u128 {
    facts
        .get(&r)
        .copied()
        .unwrap_or_else(|| full(f.registers[r.0].ty, variants))
}
fn assign(facts: &mut Facts, r: Register, mask: u128, f: &Function, variants: &[VariantType]) {
    if mask == full(f.registers[r.0].ty, variants) {
        facts.remove(&r);
    } else {
        facts.insert(r, mask);
    }
}
fn transfer(
    facts: &mut Facts,
    instruction: &Instruction,
    f: &Function,
    variants: &[VariantType],
    check: bool,
) -> Result<(), VerificationError> {
    if check && let Operation::VariantPayload { value, case, .. } = instruction.operation {
        let mask = possible(facts, value, f, variants);
        if mask & !(1u128 << case) != 0 {
            return Err(err(V::VariantPayloadRequiresAnEstablishedCase));
        }
    }
    if matches!(f.registers[instruction.destination.0].ty, Type::Variant(_)) {
        let mask = match instruction.operation {
            Operation::ConstructVariant { case, .. } => 1u128 << case,
            Operation::EndScope(value) | Operation::RenewScope(value) => {
                possible(facts, value, f, variants)
            }
            _ => full(f.registers[instruction.destination.0].ty, variants),
        };
        assign(facts, instruction.destination, mask, f, variants);
    }
    Ok(())
}
/// Prove active-case access along reachable control-flow edges after structural checks.
pub(super) fn verify_payload_access(
    f: &Function,
    variants: &[VariantType],
) -> Result<(), VerificationError> {
    if !f
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .any(|i| matches!(i.operation, Operation::VariantPayload { .. }))
    {
        return Ok(());
    }
    let tagged = f
        .registers
        .iter()
        .filter(|r| matches!(r.ty, Type::Variant(_)))
        .count();
    if tagged.saturating_mul(f.blocks.len()) > 1_048_576 {
        return Err(err(V::VariantFlowAnalysisBudgetExceeded).budget(
            "variant flow states",
            1_048_576,
            tagged.saturating_mul(f.blocks.len()),
        ));
    }
    let tests: BTreeMap<_, _> = f
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter_map(|i| {
            if let Operation::IsCase { value, case, .. } = i.operation {
                Some((i.destination, (value, case)))
            } else {
                None
            }
        })
        .collect();
    let mut incoming: Vec<Option<Facts>> = vec![None; f.blocks.len()];
    incoming[0] = Some(Facts::new());
    let mut queue = VecDeque::from([0]);
    let mut queued = vec![false; f.blocks.len()];
    queued[0] = true;
    while let Some(block) = queue.pop_front() {
        queued[block] = false;
        let mut facts = incoming[block].clone().expect("queued facts");
        for i in &f.blocks[block].instructions {
            transfer(&mut facts, i, f, variants, false)?;
        }
        let mut edges = Vec::new();
        match &f.blocks[block].terminator {
            Terminator::Jump { target, arguments } => {
                let masks: Vec<_> = arguments
                    .iter()
                    .map(|r| possible(&facts, *r, f, variants))
                    .collect();
                for (r, mask) in f.blocks[target.0].parameters.iter().zip(masks) {
                    if matches!(f.registers[r.0].ty, Type::Variant(_)) {
                        assign(&mut facts, *r, mask, f, variants);
                    }
                }
                edges.push((target.0, facts));
            }
            Terminator::Branch { condition, yes, no } => {
                let mut yes_facts = facts.clone();
                if let Some((value, case)) = tests.get(condition) {
                    let mask = possible(&facts, *value, f, variants);
                    let yes_mask = mask & (1u128 << case);
                    let no_mask = mask & !(1u128 << case);
                    if yes_mask != 0 {
                        assign(&mut yes_facts, *value, yes_mask, f, variants);
                        edges.push((yes.0, yes_facts));
                    }
                    if no_mask != 0 {
                        assign(&mut facts, *value, no_mask, f, variants);
                        edges.push((no.0, facts));
                    }
                } else {
                    edges.push((yes.0, yes_facts));
                    edges.push((no.0, facts));
                }
            }
            _ => {}
        }
        for (target, output) in edges {
            let changed = match &mut incoming[target] {
                None => {
                    incoming[target] = Some(output);
                    true
                }
                Some(previous) => {
                    let mut changed = false;
                    let keys: Vec<_> = previous.keys().copied().collect();
                    for r in keys {
                        let old = possible(previous, r, f, variants);
                        let merged = old | possible(&output, r, f, variants);
                        if old != merged {
                            assign(previous, r, merged, f, variants);
                            changed = true;
                        }
                    }
                    changed
                }
            };
            if changed && !queued[target] {
                queue.push_back(target);
                queued[target] = true;
            }
        }
    }
    for (b, facts) in f.blocks.iter().zip(incoming) {
        if let Some(mut facts) = facts {
            for i in &b.instructions {
                transfer(&mut facts, i, f, variants, true)?;
            }
        }
    }
    Ok(())
}
