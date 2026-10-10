//! Bounded, one-at-a-time projection of retained inference into editor text.
use super::*;
use std::cell::Cell;

const MAX_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
const MAX_WORK: usize = 50_000;

fn limit(resource: &str, maximum: usize, observed: usize, at: Span) -> Diagnostic {
    type_diagnostics::limit(resource, maximum, observed, "R068", at)
}
fn charge(work: &Cell<usize>, units: usize, maximum: usize, at: Span) -> Result<(), Diagnostic> {
    let observed = work.get().saturating_add(units);
    if observed > maximum {
        return Err(limit("editor inferred type work", maximum, observed, at));
    }
    work.set(observed);
    Ok(())
}
fn walk(
    ty: &Ty,
    depth: usize,
    nodes: &mut usize,
    work: &Cell<usize>,
    maximum: usize,
    at: Span,
) -> Result<(), Diagnostic> {
    charge(work, 1, maximum, at)?;
    *nodes = nodes.saturating_add(1);
    if depth >= MAX_TYPE_DEPTH {
        return Err(limit(
            "editor inferred type depth",
            MAX_TYPE_DEPTH,
            depth + 1,
            at,
        ));
    }
    if *nodes > MAX_MATERIALIZED_TYPE_NODES {
        return Err(limit(
            "editor inferred type nodes",
            MAX_MATERIALIZED_TYPE_NODES,
            *nodes,
            at,
        ));
    }
    match ty {
        Ty::Named(name, arguments) => {
            charge(work, name.len().div_ceil(8), maximum, at)?;
            for argument in arguments {
                walk(argument, depth + 1, nodes, work, maximum, at)?;
            }
        }
        Ty::Rigid { name, .. } => charge(work, name.len().div_ceil(8), maximum, at)?,
        Ty::Function(parameters, result, _) => {
            for (label, argument) in parameters {
                charge(work, label.len().div_ceil(8), maximum, at)?;
                walk(argument, depth + 1, nodes, work, maximum, at)?;
            }
            walk(result, depth + 1, nodes, work, maximum, at)?;
        }
        _ => {}
    }
    Ok(())
}
struct External<'a> {
    names: Option<&'a presentation::NamePresentation>,
    bytes: usize,
}
impl Drop for External<'_> {
    fn drop(&mut self) {
        if let Some(names) = self.names {
            names.release_external(self.bytes);
        }
    }
}
fn visit_bindings(
    bindings: &[(Span, Ty)],
    names: Option<&presentation::NamePresentation>,
    extra_retained_bytes: usize,
    maximum_work: usize,
    mut visit: impl FnMut(Span, String) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let Some((at, _)) = bindings.first() else {
        return Ok(());
    };
    let maximum_work = maximum_work.min(MAX_WORK);
    let work = Cell::new(0);
    charge(&work, bindings.len(), maximum_work, *at)?;
    if extra_retained_bytes > MAX_BYTES {
        return Err(limit(
            "editor inferred type bytes",
            MAX_BYTES,
            extra_retained_bytes,
            *at,
        ));
    }
    if let Some(names) = names {
        names.reserve_external(extra_retained_bytes, *at)?;
    }
    let _external = External {
        names,
        bytes: extra_retained_bytes,
    };
    let mut used = extra_retained_bytes;
    for (span, ty) in bindings {
        walk(ty, 0, &mut 0, &work, maximum_work, *span)?;
        let display = presentation::Presentation::prepare(
            presentation::Context {
                names,
                work: Some(&work),
                checking_work: 0,
                maximum_work: Some(maximum_work),
            },
            *span,
            &[ty],
            &[],
        )?;
        let text = display.bounded_editor_type(ty, &work, maximum_work, MAX_BYTES - used)?;
        used = used.saturating_add(text.capacity());
        if used > MAX_BYTES {
            return Err(limit("editor inferred type bytes", MAX_BYTES, used, *span));
        }
        visit(*span, text)?;
    }
    Ok(())
}
impl EditorReceivers {
    pub(crate) fn binding_count(&self) -> usize {
        self.bindings.len()
    }
    pub(crate) fn binding_spans(&self) -> impl ExactSizeIterator<Item = Span> + '_ {
        self.bindings.iter().map(|(span, _)| *span)
    }
    pub(crate) fn visit_inferred_bindings(
        &self,
        extra_retained_bytes: usize,
        maximum_work: usize,
        visit: impl FnMut(Span, String) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        visit_bindings(
            &self.bindings,
            self.standard.presentation.as_deref(),
            extra_retained_bytes,
            maximum_work,
            visit,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn span() -> Span {
        rava_source::SourceStore::default()
            .add(
                "bindings.rava",
                b"value",
                rava_source::SourceLimit::default(),
            )
            .unwrap()
            .span(0..5)
            .unwrap()
    }
    #[test]
    fn aggregate_work_and_transferred_output_observe_exact_boundaries() {
        let at = span();
        let bindings = [(at, Ty::Int), (at, Ty::Int)];
        let mut seen = Vec::new();
        visit_bindings(&bindings, None, MAX_BYTES - 6, 6, |span, text| {
            seen.push((span, text));
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, [(at, "Int".into()), (at, "Int".into())]);
        for (bytes, work) in [(MAX_BYTES - 5, 6), (MAX_BYTES - 6, 5)] {
            let mut count = 0;
            let error = visit_bindings(&bindings, None, bytes, work, |_, _| {
                count += 1;
                Ok(())
            })
            .unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(count, 1);
        }
    }
    #[test]
    fn visitor_failure_stops_before_a_later_type() {
        let at = span();
        let bindings = [(at, Ty::Int), (at, Ty::rigid(0, "x".repeat(500_000)))];
        let mut count = 0;
        let error = visit_bindings(&bindings, None, 0, MAX_WORK, |_, _| {
            count += 1;
            Err(Diagnostic::error("E_TEST_STOP", "visitor stopped"))
        })
        .unwrap_err();
        assert_eq!(error.code, "E_TEST_STOP");
        assert_eq!(count, 1);
    }
    #[test]
    fn bounded_legacy_writer_preserves_existing_type_text() {
        let at = span();
        let types = [
            Ty::Int,
            Ty::Number,
            Ty::String,
            Ty::Bool,
            Ty::Unit,
            Ty::Never,
            Ty::Var(3),
            Ty::rigid(7, "Element"),
            Ty::named("Option", vec![Ty::String]),
            Ty::named("Outcome", vec![Ty::Int, Ty::String]),
            Ty::named("Pair", vec![Ty::Int, Ty::Bool]),
            Ty::named("Dictionary", vec![Ty::String, Ty::list(Ty::Int)]),
            Ty::named("$Validated:account name", vec![Ty::String]),
            Ty::named("Custom", vec![Ty::Int, Ty::String]),
            Ty::Function(vec![("from".into(), Ty::String)], Box::new(Ty::Bool), 3),
        ];
        for ty in types {
            let expected = ty.display();
            let mut actual = None;
            visit_bindings(&[(at, ty)], None, 0, MAX_WORK, |_, text| {
                actual = Some(text);
                Ok(())
            })
            .unwrap();
            assert_eq!(actual.as_deref(), Some(expected.as_str()));
        }
    }
    #[test]
    fn count_admission_precedes_any_callback_and_caller_cannot_raise_the_cap() {
        let at = span();
        let bindings = [(at, Ty::Int), (at, Ty::Int)];
        let mut count = 0;
        assert!(
            visit_bindings(&bindings, None, 0, 1, |_, _| {
                count += 1;
                Ok(())
            })
            .is_err()
        );
        assert_eq!(count, 0);
        let bindings = [(at, Ty::rigid(0, "x".repeat(400_000)))];
        assert!(
            visit_bindings(&bindings, None, 0, usize::MAX, |_, _| {
                count += 1;
                Ok(())
            })
            .is_err()
        );
        assert_eq!(count, 0);
    }
    #[test]
    fn depth_limit_reports_its_own_exact_boundary() {
        let at = span();
        let mut ty = Ty::Int;
        for _ in 1..MAX_TYPE_DEPTH {
            ty = Ty::list(ty);
        }
        visit_bindings(&[(at, ty.clone())], None, 0, MAX_WORK, |_, _| Ok(())).unwrap();
        let error =
            visit_bindings(&[(at, Ty::list(ty))], None, 0, MAX_WORK, |_, _| Ok(())).unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        assert!(error.explanation.unwrap().facts.iter().any(|fact| matches!(
            &fact.value,
            rava_source::diagnostic::FactValue::Budget {
                name, maximum: Some(128), observed: Some(129),
            } if name == "editor inferred type depth"
        )));
    }
    #[test]
    fn incomplete_resolved_copies_keep_inferred_types_and_original_receivers() {
        use crate::{
            editor::ReceiverContext,
            package::{Package, local},
            standard::StandardContext,
        };
        use std::{
            path::PathBuf,
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
        };
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(format!(
            "rava-binding-copies-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let fixture = Fixture(root);
        for name in ["app", "left", "right"] {
            std::fs::create_dir_all(fixture.0.join(name)).unwrap();
        }
        let prefix = "[project]\nname='binding fixture'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
        let leaf_manifest = format!(
            "{prefix}[package]\nname='shared'\nversion='1.0.0'\nexports=['Shared']\n[modules]\nShared='main.rava'\n"
        );
        let source = "# Café 😀\r\ndomain Shared\r\ntype Parcel has\r\n  amount of Int\r\ndef consume(value of Parcel) ret Int =\r\n  return value.amount\r\npublic def inspect() ret Int =\r\n  let parcel be Parcel { amount: 42 }\r\n  return call consume(value:\r\n";
        for name in ["left", "right"] {
            std::fs::write(fixture.0.join(name).join("rava.toml"), &leaf_manifest).unwrap();
            std::fs::write(fixture.0.join(name).join("main.rava"), source).unwrap();
        }
        let manifest = fixture.0.join("app/rava.toml");
        std::fs::write(&manifest, format!("{prefix}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n")).unwrap();
        std::fs::write(fixture.0.join("app/main.rava"), "domain App\nimport Left.Shared as First\nimport Right.Shared as Second\ndef main() ret Int =\n  return 0\n").unwrap();
        let discovery = Arc::new(local::capture(&manifest).unwrap());
        let identities = local::identify_local(
            &discovery,
            &local::LocalIdentityContext::new(
                "0.1/M06-04-tasks",
                rava_source::package_identity::Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        let package = Package::from_local_capture(
            discovery,
            identities,
            &StandardContext::from_root(fixture.0.join("absent-standard")),
        )
        .unwrap();
        assert!(package.compile(None).is_err());
        let context = ReceiverContext::from_package(&package).unwrap();
        assert_eq!(context.binding_count(), context.binding_spans().len());
        let graph = package.resolved_sources().unwrap();
        let mut inferred = Vec::new();
        context
            .visit_inferred_bindings(0, MAX_WORK, |span, text| {
                inferred.push((span, text));
                Ok(())
            })
            .unwrap();
        let (binding, ty) = inferred
            .iter()
            .find(|(span, _)| {
                graph
                    .source(local::PhysicalSourceId {
                        file: span.file(),
                        revision: span.revision(),
                    })
                    .is_some_and(|original| {
                        original
                            .snapshot()
                            .slice(*span)
                            .is_ok_and(|text| text.contains("parcel"))
                    })
            })
            .unwrap();
        assert_eq!(ty, "Parcel");
        let representative = local::PhysicalSourceId {
            file: binding.file(),
            revision: binding.revision(),
        };
        let copies: Vec<_> = graph
            .sources()
            .iter()
            .filter(|copy| copy.representative() == representative)
            .collect();
        assert_eq!(copies.len(), 2);
        for copy in copies {
            let original = copy.snapshot();
            let local_binding = original.span(binding.range()).unwrap();
            let access = original
                .span(
                    source.find("return call consume").unwrap()
                        ..source.find("return call consume").unwrap(),
                )
                .unwrap();
            assert_eq!(
                context.fields(local_binding, &[], access),
                [("amount".into(), "Int".into())]
            );
            let changed = rava_source::SourceStore::default()
                .add(
                    original.name(),
                    source.as_bytes(),
                    rava_source::SourceLimit::default(),
                )
                .unwrap();
            assert!(
                context
                    .fields(
                        changed.span(binding.range()).unwrap(),
                        &[],
                        changed.span(access.range()).unwrap()
                    )
                    .is_empty()
            );
        }
    }
}
