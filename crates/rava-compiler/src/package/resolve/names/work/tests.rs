use super::*;
use crate::package::interface::admission::{Budget, MAXIMUM};
use rava_source::{
    Label,
    diagnostic::{Explanation, Fact, FactValue, Proposal, SourceEdit},
};
use std::{cell::Cell, cell::RefCell, mem::size_of};

const BASELINE: usize = 713;
const WORK_MAXIMUM: usize = 1_000_000;

#[derive(Clone)]
struct Request<'a> {
    name: &'a str,
    category: &'a str,
    owner: &'a str,
    alternatives: Vec<String>,
    at: Span,
}

fn original() -> (SourceSnapshot, Span, Span) {
    let source = rava_source::SourceStore::default()
        .add(
            "resolver-ação.rava",
            "# pré😸\r\ndomain Library\r\ndef main() ret Int =\r\n  return café\r\n".as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone();
    let start = source.text().find("café").unwrap();
    let at = source.span(start..start + "café".len()).unwrap();
    let preparation = source.span(0..0).unwrap();
    (source, at, preparation)
}

fn invoke(
    source: &SourceSnapshot,
    request: Request<'_>,
    work: Option<&dyn Fn(usize) -> Result<(), Diagnostic>>,
    metadata: Option<&dyn Fn(usize) -> Result<(), Diagnostic>>,
) -> Result<Diagnostic, Diagnostic> {
    let origin = ModuleOrigin::Resolved;
    let owner = ModuleIdentity::Project {
        domain: "Library".into(),
    };
    let calls = RefCell::new(crate::standard_intrinsics::Calls::default());
    let symbols = BTreeMap::new();
    let resolver = Resolver {
        unqualified_root: false,
        namespace_work: work,
        namespace_diagnostics: metadata,
        namespace_index: None,
        own_namespace: None,
        origin: &origin,
        standard_calls: &calls,
        domain: "Library",
        owner: &owner,
        linked_symbols: None,
        source,
        symbols: &symbols,
        aliases: BTreeMap::new(),
        alias_origins: BTreeMap::new(),
        adapter_bridges: None,
    };
    resolver.unknown(
        request.name,
        request.category,
        request.owner,
        request.alternatives,
        request.at,
    )
}

fn request(at: Span) -> Request<'static> {
    Request {
        name: "café",
        category: "function",
        owner: "Library.É",
        alternatives: ["cafe", "cafés", "cáfe", "😸café", "café", "caffé"]
            .into_iter()
            .map(String::from)
            .collect(),
        at,
    }
}

fn trace(source: &SourceSnapshot, request: Request<'_>) -> (Diagnostic, Vec<usize>, usize) {
    let charges = RefCell::new(Vec::new());
    let reserved = Cell::new(None);
    let work = |count| {
        charges.borrow_mut().push(count);
        Ok(())
    };
    let metadata = |bytes| {
        assert_eq!(reserved.replace(Some(bytes)), None);
        Ok(())
    };
    let diagnostic = invoke(source, request, Some(&work), Some(&metadata)).unwrap();
    (diagnostic, charges.into_inner(), reserved.get().unwrap())
}

fn budget_fact(error: &Diagnostic, maximum: usize, observed: usize) {
    let explanation = error.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    assert!(explanation.facts.iter().any(|fact| matches!(
        fact.value,
        FactValue::Budget { maximum: limit, observed: actual, .. }
            if limit == Some(maximum as u64) && actual == Some(observed as u64)
    )));
}

#[test]
fn activation_keeps_complete_ordinary_output_and_original_unicode_crlf_edits() {
    let (source, at, _) = original();
    let bytes = source.text().as_bytes().to_vec();
    for mut input in [
        request(at),
        Request {
            name: "Core.missing",
            category: "type",
            owner: "Core",
            alternatives: Vec::new(),
            at,
        },
        Request {
            name: "call",
            category: "import alias",
            owner: "Library.É",
            alternatives: ["call", "call", "calls"].map(String::from).into(),
            at,
        },
    ] {
        let expected = invoke(&source, input.clone(), None, None).unwrap();
        let (actual, charges, bound) = trace(&source, input.clone());
        assert_eq!(actual, expected);
        assert!(bound > d::unknown_work_metadata_bytes());
        assert!(charges.iter().sum::<usize>() > 0);
        assert_eq!(actual.labels[0].span, at);
        for proposal in &actual.explanation.as_ref().unwrap().proposals {
            assert_eq!(proposal.edits[0].span, at);
            assert_eq!(source.slice(proposal.edits[0].span).unwrap(), "café");
        }
        input
            .alternatives
            .extend((0..257).map(|_| "unrelated".into()));
        let expected = invoke(&source, input.clone(), None, None).unwrap();
        let (actual, _, _) = trace(&source, input);
        assert_eq!(actual, expected);
        assert!(actual.explanation.as_ref().unwrap().assistance_truncated);
    }
    assert_eq!(source.text().as_bytes(), bytes);
}

#[test]
fn activation_admits_complete_output_at_exact_and_one_byte_short_live_baselines() {
    let (source, at, preparation) = original();
    let input = request(at);
    let (expected, charges, required) = trace(&source, input.clone());
    let input_backing = input.alternatives.capacity() * size_of::<String>()
        + input
            .alternatives
            .iter()
            .map(String::capacity)
            .sum::<usize>();
    let baseline = BASELINE + input_backing + source.text().len();
    let maximum = baseline + required;
    assert!(maximum < MAXIMUM);
    for _ in 0..2 {
        for short in [0, 1] {
            let budget = RefCell::new(Budget::package(
                maximum - short,
                preparation,
                "resolved package metadata bytes",
            ));
            budget.borrow_mut().reserve(baseline).unwrap();
            let used = Cell::new(713usize);
            let visits = Cell::new(0usize);
            let work = |count| {
                visits.set(visits.get() + 1);
                used.set(used.get() + count);
                Ok(())
            };
            let metadata = |bytes| budget.borrow_mut().reserve(bytes);
            let result = invoke(&source, input.clone(), Some(&work), Some(&metadata));
            if short == 0 {
                assert_eq!(result.unwrap(), expected);
                assert_eq!(budget.borrow().used(), maximum);
                assert_eq!(budget.borrow().peak(), maximum);
                assert_eq!(used.get(), 713 + charges.iter().sum::<usize>());
                assert_eq!(visits.get(), charges.len());
            } else {
                let error = result.unwrap_err();
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(error.labels[0].span, preparation);
                budget_fact(&error, maximum - 1, maximum);
                assert_eq!(budget.borrow().used(), baseline);
                assert_eq!(budget.borrow().peak(), baseline);
                // Only first-256 lengths and reservation controls ran. The
                // first unknown builder allocation starts with a later charge.
                assert_eq!(visits.get(), input.alternatives.len() + 1);
                assert_eq!(used.get(), 713 + 3 * input.alternatives.len() + 12);
            }
        }
    }
}

#[test]
fn activation_preserves_the_same_work_cursor_at_exact_and_one_step_short() {
    let (source, at, preparation) = original();
    let input = request(at);
    let (expected, charges, required) = trace(&source, input.clone());
    let steps = charges.iter().sum::<usize>();
    assert!(steps < WORK_MAXIMUM - BASELINE);
    for _ in 0..2 {
        for short in [0, 1] {
            let used = Cell::new(WORK_MAXIMUM - steps + short);
            let budget = RefCell::new(Budget::package(
                MAXIMUM,
                preparation,
                "resolved package metadata bytes",
            ));
            budget.borrow_mut().reserve(BASELINE).unwrap();
            let work = |count| {
                let observed = used.get().saturating_add(count);
                used.set(observed);
                if observed > WORK_MAXIMUM {
                    Err(d::limit(
                        "prepared import work",
                        WORK_MAXIMUM as u64,
                        observed as u64,
                        Some(preparation),
                    ))
                } else {
                    Ok(())
                }
            };
            let metadata = |bytes| budget.borrow_mut().reserve(bytes);
            let result = invoke(&source, input.clone(), Some(&work), Some(&metadata));
            assert_eq!(used.get(), WORK_MAXIMUM + short);
            assert_eq!(budget.borrow().used(), BASELINE + required);
            if short == 0 {
                assert_eq!(result.unwrap(), expected);
            } else {
                let error = result.unwrap_err();
                assert_eq!(error.labels[0].span, preparation);
                budget_fact(&error, WORK_MAXIMUM, WORK_MAXIMUM + 1);
            }
        }
    }
}

#[test]
fn activation_preinspection_ignores_alternative_tails_after_256() {
    let (source, at, _) = original();
    let prefix = (0..256)
        .map(|i| format!("unrelated{i:03}"))
        .collect::<Vec<_>>();
    let mut input = request(at);
    input.alternatives = prefix;
    input.alternatives.push("first-unread-tail".into());
    let (expected, charges, required) = trace(&source, input.clone());
    input.alternatives[256] = "😸unread".repeat(32_768);
    input
        .alternatives
        .extend((0..11).map(|_| "é-tail".repeat(1_024)));
    let (actual, actual_charges, actual_required) = trace(&source, input);
    assert_eq!(actual, expected);
    assert_eq!(actual_charges, charges);
    assert_eq!(actual_required, required);
}

#[test]
fn activation_transfers_arbitrary_work_and_metadata_refusals_without_rebuilding() {
    let (source, at, preparation) = original();
    let input = request(at);
    let (_, charges, _) = trace(&source, input.clone());
    let preinspection = input.alternatives.len() + 1;
    for stop in [
        0,
        preinspection - 1,
        preinspection,
        charges.len() / 2,
        charges.len() - 1,
    ] {
        let expected = d::limit("caller cursor", 713, 714, Some(preparation));
        let pointer = expected.message.as_ptr();
        let marker = RefCell::new(Some(expected));
        let visits = Cell::new(0usize);
        let used = Cell::new(BASELINE);
        let reservations = Cell::new(0usize);
        let work = |count| {
            let index = visits.get();
            visits.set(index + 1);
            used.set(used.get() + count);
            if index == stop {
                Err(marker.borrow_mut().take().unwrap())
            } else {
                Ok(())
            }
        };
        let metadata = |_| {
            reservations.set(reservations.get() + 1);
            Ok(())
        };
        let error = invoke(&source, input.clone(), Some(&work), Some(&metadata)).unwrap_err();
        assert_eq!(error.message.as_ptr(), pointer);
        assert_eq!(error.labels[0].span, preparation);
        assert_eq!(visits.get(), stop + 1);
        assert_eq!(
            used.get(),
            BASELINE + charges[..=stop].iter().sum::<usize>()
        );
        assert_eq!(reservations.get(), usize::from(stop >= preinspection));
    }
    let expected = d::limit("caller output owner", 713, 714, Some(preparation));
    let pointer = expected.message.as_ptr();
    let marker = RefCell::new(Some(expected));
    let used = Cell::new(BASELINE);
    let work = |count| {
        used.set(used.get() + count);
        Ok(())
    };
    let metadata = |_| Err(marker.borrow_mut().take().unwrap());
    let error = invoke(&source, input.clone(), Some(&work), Some(&metadata)).unwrap_err();
    assert_eq!(error.message.as_ptr(), pointer);
    assert_eq!(error.labels[0].span, preparation);
    assert_eq!(used.get(), BASELINE + 3 * input.alternatives.len() + 12);
}

#[test]
fn activation_bound_contains_actual_small_and_long_unicode_output_backing() {
    fn backing(diagnostic: &Diagnostic) -> usize {
        let explanation = diagnostic.explanation.as_ref().unwrap();
        let mut bytes = diagnostic.message.len()
            + diagnostic.labels.capacity() * size_of::<Label>()
            + diagnostic
                .labels
                .iter()
                .map(|v| v.message.capacity())
                .sum::<usize>()
            + diagnostic.notes.capacity() * size_of::<String>()
            + diagnostic.notes.iter().map(String::capacity).sum::<usize>()
            + size_of::<Explanation>()
            + explanation.facts.capacity() * size_of::<Fact>()
            + explanation.proposals.capacity() * size_of::<Proposal>()
            + std::mem::size_of_val(diagnostic.presentation_clipping.as_ref());
        for fact in &explanation.facts {
            bytes += match &fact.value {
                FactValue::Name {
                    spelling,
                    namespace,
                } => spelling.capacity() + namespace.capacity(),
                FactValue::Alternatives {
                    namespace,
                    owner,
                    names,
                } => {
                    namespace.capacity()
                        + owner.as_ref().map_or(0, String::capacity)
                        + names.capacity() * size_of::<String>()
                        + names.iter().map(String::capacity).sum::<usize>()
                }
                FactValue::Symbol {
                    name,
                    namespace,
                    value_type,
                } => {
                    name.capacity()
                        + namespace.capacity()
                        + value_type.as_ref().map_or(0, String::capacity)
                }
                value => panic!("unexpected unknown-name fact {value:?}"),
            };
        }
        for proposal in &explanation.proposals {
            bytes += proposal.message.capacity()
                + proposal.preview.capacity()
                + proposal.edits.capacity() * size_of::<SourceEdit>()
                + proposal
                    .edits
                    .iter()
                    .map(|v| v.replacement.capacity())
                    .sum::<usize>()
                + proposal.evidence.capacity() * size_of::<usize>();
        }
        bytes
    }
    let (source, at, _) = original();
    let name = "é".repeat(12);
    let category = "catégorie😸".repeat(64);
    let owner = "Propriétaire.É😸".repeat(64);
    for alternatives in [Vec::new(), (0..256).map(|i| format!("{name}{i}")).collect()] {
        let input = Request {
            name: &name,
            category: &category,
            owner: &owner,
            alternatives,
            at,
        };
        let (diagnostic, _, required) = trace(&source, input);
        assert!(required >= backing(&diagnostic));
    }
    let (diagnostic, _, required) = trace(
        &source,
        Request {
            name: "Core.missing",
            category: "type",
            owner: "Core",
            alternatives: Vec::new(),
            at,
        },
    );
    assert!(required >= backing(&diagnostic));
}
