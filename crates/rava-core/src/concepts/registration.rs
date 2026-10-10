//! Canonical native semantic rows. Source key bodies remain ordinary compiled calls.
use super::*;
use crate::resources::Schema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const SCHEMA_VERSION: u32 = 1;
pub const HELPER_RECIPE_VERSION: u32 = 1;
pub const MAX_WORK: usize = 1_048_576;
pub const MAX_REGISTRATION_BYTES: usize = crate::MAX_SCHEMA_BYTES * 4;
pub const SCHEMA: &str = "Rava semantics 1\nwork=begin-v1,tick-v1,end-v1;max=1048576;counter=outer-monotonic;frame=restore-membership\nrecipe=1\ntable={schema:u32,rows:[{kind:u32,comparison:none|legacy|generated,equality:rule,order:rule,needs_source_comparison:bool,safety:{copyable:bool,comparison_safe:bool,transferable:guaranteed|inspect_value|forbidden}}]}\nrule=none|legacy|structural{container:record|variant|list|set|dictionary,children:[u32]}|selected{result:u32}\n";
pub const SYMBOL: &str =
    "rava_semantics_v1_98069fede879002c2e55febe888808513fbd441ab05aefd71d700cba5b830085";
#[macro_export]
macro_rules! export_semantics_identity {
    ($body:block) => {
        #[allow(unsafe_code)]
        #[unsafe(export_name = "rava_semantics_v1_98069fede879002c2e55febe888808513fbd441ab05aefd71d700cba5b830085")]
        pub extern "C-unwind" fn rava_semantics_identity() $body
    };
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonMode {
    None,
    Legacy,
    Generated,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Rule {
    None,
    Legacy,
    Structural {
        container: ContainerRule,
        children: Vec<u32>,
    },
    Selected {
        result: u32,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticRow {
    pub kind: u32,
    pub comparison: ComparisonMode,
    pub equality: Rule,
    pub order: Rule,
    pub needs_source_comparison: bool,
    pub safety: ConcreteSafety,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    pub schema: u32,
    pub rows: Vec<SemanticRow>,
}
impl Registration {
    pub fn encode(&self) -> Result<Vec<u8>, VerificationError> {
        struct Count(usize);
        impl std::io::Write for Count {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0 = self
                    .0
                    .checked_add(b.len())
                    .filter(|n| *n <= MAX_REGISTRATION_BYTES)
                    .ok_or_else(|| std::io::Error::other("semantic registration budget"))?;
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        serde_json::to_writer(Count(0), self).map_err(|_| err(V::ConceptBudgetExceeded))?;
        serde_json::to_vec(self).map_err(|_| err(V::ConceptBudgetExceeded))
    }
}
#[derive(Clone, Debug)]
pub struct CheckedRegistration {
    rows: BTreeMap<u32, SemanticRow>,
}
impl CheckedRegistration {
    pub fn row(&self, kind: u32) -> Option<&SemanticRow> {
        self.rows.get(&kind)
    }
    pub fn permits_raw(&self, kind: u32, capability: ComparisonCapability) -> bool {
        if kind <= 4 {
            return capability == ComparisonCapability::Equality || matches!(kind, 0 | 3 | 4);
        }
        self.row(kind).is_some_and(|row| {
            !row.needs_source_comparison
                && match capability {
                    ComparisonCapability::Equality => row.equality != Rule::None,
                    ComparisonCapability::Order => row.order != Rule::None,
                }
        })
    }
}
impl VerifiedProgram {
    pub fn semantic_registration(&self) -> Option<Registration> {
        let concepts = self.concepts()?;
        let rule = |id: PlanId| match &concepts.plans()[id.0].kind {
            PlanKind::None => Rule::None,
            PlanKind::Legacy => Rule::Legacy,
            PlanKind::Structural { children, rule } => Rule::Structural {
                container: *rule,
                children: children
                    .iter()
                    .map(|id| concepts.plans()[id.0].ty.native_kind())
                    .collect(),
            },
            PlanKind::SelectedKey { result, .. } => Rule::Selected {
                result: result.native_kind(),
            },
        };
        let rows = self
            .metadata()
            .iter()
            .map(|meta| {
                let equality = concepts
                    .plan(meta.ty, ComparisonCapability::Equality)
                    .expect("verified equality");
                let order = concepts
                    .plan(meta.ty, ComparisonCapability::Order)
                    .expect("verified order");
                let needs_source = concepts
                    .needs_source_comparison(equality)
                    .expect("verified propagation")
                    || concepts
                        .needs_source_comparison(order)
                        .expect("verified propagation");
                let eq = rule(equality);
                SemanticRow {
                    kind: meta.ty.native_kind(),
                    comparison: if eq == Rule::None {
                        ComparisonMode::None
                    } else if needs_source {
                        ComparisonMode::Generated
                    } else {
                        ComparisonMode::Legacy
                    },
                    equality: eq,
                    order: rule(order),
                    needs_source_comparison: needs_source,
                    safety: concepts.safety(meta.ty).expect("verified safety"),
                }
            })
            .collect();
        Some(Registration {
            schema: SCHEMA_VERSION,
            rows,
        })
    }
}
fn bad() -> VerificationError {
    err(V::ConceptPlanInvalid)
}
fn field<S: Schema>(s: &S, kind: u32, index: usize) -> Result<u32, VerificationError> {
    s.fields(kind)
        .and_then(|f| f.get(index).map(|(_, k)| *k))
        .ok_or_else(bad)
}
fn list<S: Schema>(s: &S, kind: u32) -> Result<u32, VerificationError> {
    if s.role(kind) != crate::TypeRole::List as u8 {
        return Err(bad());
    }
    let link = s
        .cases(kind)
        .and_then(|c| c.get(1).and_then(|(_, k)| *k))
        .ok_or_else(bad)?;
    field(s, link, 0)
}
fn layout<S: Schema>(s: &S, kind: u32) -> Result<(ContainerRule, Vec<u32>), VerificationError> {
    Ok(match s.role(kind) {
        4 => (ContainerRule::List, vec![list(s, kind)?]),
        9 => (ContainerRule::Set, vec![list(s, field(s, kind, 0)?)?]),
        10 => {
            let pair = list(s, field(s, kind, 0)?)?;
            (
                ContainerRule::Dictionary,
                vec![field(s, pair, 0)?, field(s, pair, 1)?],
            )
        }
        _ => {
            if let Some(fields) = s.fields(kind) {
                (
                    ContainerRule::Record,
                    fields.into_iter().map(|(_, k)| k).collect(),
                )
            } else {
                (
                    ContainerRule::Variant,
                    s.cases(kind)
                        .ok_or_else(bad)?
                        .into_iter()
                        .filter_map(|(_, k)| k)
                        .collect(),
                )
            }
        }
    })
}
fn legacy<S: Schema>(s: &S, kind: u32, order: bool) -> bool {
    if kind <= 4 {
        return !order || matches!(kind, 0 | 3 | 4);
    }
    let role = s.role(kind);
    let native_order = matches!(role, 6..=8)
        || s.nominal_ref(kind).is_some_and(|n| {
            matches!(
                &n.declaration.module,
                rava_source::identity::ModuleIdentity::Core { .. }
            ) && matches!(
                n.declaration.name.first().map(String::as_str),
                Some("Instant" | "Duration")
            )
        });
    if order {
        native_order
            || s.cases(kind)
                .is_some_and(|c| c.iter().all(|(_, k)| k.is_none()))
    } else {
        // Text, runtime-opaque values and every bundled carrier that offers
        // equality compare natively.
        matches!(role, 16 | 33)
            || crate::standard::carrier_role(role).is_some_and(|carrier| carrier.equality)
            || native_order
    }
}
/// Check complete aggregate rows against the sealed layout contract. The source
/// compiler has already admitted selected keys; this boundary verifies their
/// native plan shape, derived propagation and storage properties.
pub fn validate<S: Schema>(
    s: &S,
    aggregate_kinds: &[u32],
    registration: &Registration,
) -> Result<CheckedRegistration, VerificationError> {
    if registration.schema != SCHEMA_VERSION
        || registration.rows.len() != aggregate_kinds.len()
        || registration.rows.len() > crate::MAX_RECORD_TYPES + crate::MAX_VARIANT_TYPES
    {
        return Err(bad());
    }
    let expected: BTreeSet<_> = aggregate_kinds.iter().copied().collect();
    if expected.len() != aggregate_kinds.len() {
        return Err(bad());
    }
    let safety = derive_schema_safety(s, aggregate_kinds)?;
    let mut rows = BTreeMap::new();
    let mut edge_count = 0usize;
    for row in &registration.rows {
        for rule in [&row.equality, &row.order] {
            edge_count = edge_count
                .checked_add(match rule {
                    Rule::Structural { children, .. } => children.len(),
                    Rule::Selected { .. } => 1,
                    _ => 0,
                })
                .filter(|n| *n <= crate::MAX_SEMANTIC_FACTS)
                .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
        }
    }
    for row in &registration.rows {
        if !expected.contains(&row.kind)
            || rows.insert(row.kind, row.clone()).is_some()
            || safety.get(&row.kind) != Some(&row.safety)
        {
            return Err(err(V::ConceptSafetyMismatch));
        }
    }
    let kinds: Vec<_> = (0..=4).chain(expected.iter().copied()).collect();
    let index: BTreeMap<_, _> = kinds.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    let mut rules = Vec::with_capacity(kinds.len() * 2);
    for kind in &kinds {
        if *kind <= 4 {
            rules.push(if legacy(s, *kind, false) {
                Rule::Legacy
            } else {
                Rule::None
            });
            rules.push(if legacy(s, *kind, true) {
                Rule::Legacy
            } else {
                Rule::None
            });
        } else {
            rules.push(rows[kind].equality.clone());
            rules.push(rows[kind].order.clone());
        }
    }
    let mut graph = vec![vec![]; rules.len()];
    let mut selected = vec![false; rules.len()];
    for (i, rule) in rules.iter().enumerate() {
        let kind = kinds[i / 2];
        let order = i % 2 == 1;
        if !safety[&kind].comparison_safe && *rule != Rule::None {
            return Err(bad());
        }
        match rule {
            Rule::None => {}
            Rule::Legacy => {
                if !legacy(s, kind, order) {
                    return Err(bad());
                }
            }
            Rule::Structural {
                container,
                children,
            } => {
                if order || layout(s, kind)? != (*container, children.clone()) {
                    return Err(bad());
                }
                for child in children {
                    graph[i].push(index.get(child).ok_or_else(bad)? * 2);
                }
            }
            Rule::Selected { result } => {
                if kind <= 4
                    || s.role(kind) != crate::TypeRole::Nominal as u8
                    || s.nominal_ref(kind).is_none()
                {
                    return Err(bad());
                }
                selected[i] = true;
                graph[i].push(index.get(result).ok_or_else(bad)? * 2 + usize::from(order));
            }
        }
    }
    super::plans::acyclic_selected(&graph, &selected)?;
    let mut parents = vec![vec![]; rules.len()];
    for (from, edges) in graph.iter().enumerate() {
        for child in edges {
            if rules[*child] == Rule::None {
                return Err(bad());
            }
            parents[*child].push(from);
        }
    }
    let mut needs = selected.clone();
    let mut pending: VecDeque<_> = selected
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.then_some(i))
        .collect();
    while let Some(child) = pending.pop_front() {
        for parent in &parents[child] {
            if !needs[*parent] {
                needs[*parent] = true;
                pending.push_back(*parent);
            }
        }
    }
    for row in rows.values() {
        let i = index[&row.kind] * 2;
        let source = needs[i] || needs[i + 1];
        let mode = if row.equality == Rule::None {
            ComparisonMode::None
        } else if source {
            ComparisonMode::Generated
        } else {
            ComparisonMode::Legacy
        };
        if row.needs_source_comparison != source || row.comparison != mode {
            return Err(bad());
        }
    }
    Ok(CheckedRegistration { rows })
}
#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    #[test]
    fn guard_covers_canonical_schema() {
        assert_eq!(
            SYMBOL,
            format!("rava_semantics_v1_{:x}", Sha256::digest(SCHEMA.as_bytes()))
        );
    }
    /// Every bundled carrier compares natively exactly when its table row
    /// offers equality, and none is ordered.
    #[test]
    fn carriers_compare_natively_as_the_table_says() {
        struct Carrier(u8);
        impl Schema for Carrier {
            fn name(&self, _kind: u32) -> String {
                String::new()
            }
            fn role(&self, _kind: u32) -> u8 {
                self.0
            }
            fn fields(&self, _kind: u32) -> Option<Vec<(String, u32)>> {
                Some(vec![])
            }
            fn cases(&self, _kind: u32) -> Option<Vec<(String, Option<u32>)>> {
                None
            }
        }
        for carrier in crate::standard::CARRIERS {
            assert_eq!(legacy(&Carrier(carrier.role), 5, false), carrier.equality);
            assert!(!legacy(&Carrier(carrier.role), 5, true));
        }
    }
}
