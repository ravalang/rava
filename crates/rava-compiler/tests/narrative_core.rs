//! Verify the native-operation boundary for typed dynamic data.
mod support;
use rava_core::{CollectionOp, Operation, TypeRole, VerifiedProgram};
use rava_source::{SourceLimit, SourceStore};
fn program() -> VerifiedProgram {
    let text = r#"def finite(value of Number) ret Outcome of FiniteDecimal because JsonIssue =
  return call finite decimal(value: value)
def selector(value of String) ret Outcome of Selector because SelectorIssue =
  return call compile selector(source: value)
def nodes(tree of DataTree, selector of Selector) ret List of DataNode =
  return call select nodes(in: tree, using: selector)
def node(tree of DataTree, selector of Selector) ret Outcome of (Option of DataNode) because SelectionIssue =
  return call select one(in: tree, using: selector)
def replace(tree of DataTree, selector of Selector, value of DataNode) ret Outcome of DataTree because SelectionIssue =
  return call replace one(in: tree, using: selector, with: value)
"#;
    let source = SourceStore::default()
        .add("tree-core.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap()
}
#[test]
fn tree_operations_have_checked_arity_and_operand_roles() {
    let p = program();
    let mut seen = std::collections::BTreeSet::new();
    for (fi, f) in p.functions().iter().enumerate() {
        for (bi, b) in f.blocks.iter().enumerate() {
            for (ii, i) in b.instructions.iter().enumerate() {
                let Operation::Collection { operation, .. } = &i.operation else {
                    continue;
                };
                seen.insert(*operation as u32);
                for extra in [false, true] {
                    let mut fs = p.functions().to_vec();
                    let Operation::Collection { arguments, .. } =
                        &mut fs[fi].blocks[bi].instructions[ii].operation
                    else {
                        unreachable!()
                    };
                    if extra {
                        arguments.push(arguments[0]);
                    } else {
                        arguments.pop();
                    }
                    assert!(
                        support::reverify(
                            &p,
                            fs,
                            p.records().to_vec(),
                            p.variants().to_vec(),
                            p.metadata().to_vec()
                        )
                        .is_err()
                    );
                }
                let mut fs = p.functions().to_vec();
                let Operation::Collection { operation: op, .. } =
                    &mut fs[fi].blocks[bi].instructions[ii].operation
                else {
                    unreachable!()
                };
                *op = if operation.arity() == 1 {
                    CollectionOp::SetFromList
                } else {
                    CollectionOp::Contains
                };
                assert!(
                    support::reverify(
                        &p,
                        fs,
                        p.records().to_vec(),
                        p.variants().to_vec(),
                        p.metadata().to_vec()
                    )
                    .is_err()
                );
            }
        }
    }
    assert_eq!(seen, [18, 19, 20, 21, 22].into_iter().collect());
}
#[test]
fn collection_operations_require_metadata_through_every_verifier_entry() {
    let p = program();
    assert!(
        rava_core::verify_with_data(
            p.functions().to_vec(),
            p.records().to_vec(),
            p.variants().to_vec()
        )
        .is_err()
    );
    assert!(
        support::reverify(
            &p,
            p.functions().to_vec(),
            p.records().to_vec(),
            p.variants().to_vec(),
            p.metadata().to_vec()
        )
        .is_ok()
    );
}
#[test]
fn dynamic_type_roles_validate_their_layouts() {
    let p = program();
    let mut checked = 0;
    for (index, meta) in p.metadata().iter().enumerate() {
        if !matches!(
            meta.role,
            TypeRole::DataNode
                | TypeRole::DataTree
                | TypeRole::Selector
                | TypeRole::FiniteDecimal
                | TypeRole::SelectorIssue
                | TypeRole::SelectionIssue
        ) {
            continue;
        }
        let mut metadata = p.metadata().to_vec();
        metadata[index].role = TypeRole::Pair;
        assert!(
            support::reverify(
                &p,
                p.functions().to_vec(),
                p.records().to_vec(),
                p.variants().to_vec(),
                metadata
            )
            .is_err(),
            "{:?}",
            meta.role
        );
        checked += 1;
    }
    assert!(checked >= 6);
}
