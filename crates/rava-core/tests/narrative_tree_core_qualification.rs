//! Direct verification of recursive dynamic-tree layouts and operation contracts.
use rava_core::*;
use rava_source::{SourceLimit, SourceStore, Span};
use std::collections::BTreeMap;

fn span() -> Span {
    static SPAN: std::sync::OnceLock<Span> = std::sync::OnceLock::new();
    *SPAN.get_or_init(|| {
        SourceStore::default()
            .add("narrative-core.rava", b"", SourceLimit::default())
            .unwrap()
            .span(0..0)
            .unwrap()
    })
}

#[derive(Default, Clone)]
struct Layouts {
    records: Vec<RecordType>,
    variants: Vec<VariantType>,
    metadata: Vec<TypeMetadata>,
    lists: BTreeMap<u32, Type>,
    pairs: BTreeMap<(u32, u32), Type>,
}
impl Layouts {
    fn record(&mut self, name: &str, fields: &[(&str, Type)], role: TypeRole) -> Type {
        let ty = Type::Record(RecordId(self.records.len()));
        self.records.push(RecordType {
            name: format!("{name}{}", self.records.len()),
            span: span(),
            fields: fields
                .iter()
                .map(|(name, ty)| RecordField {
                    name: (*name).into(),
                    ty: *ty,
                    span: span(),
                })
                .collect(),
        });
        self.metadata.push(TypeMetadata {
            semantics: None,
            nominal: None,
            form: None,
            rule_public: None,
            ty,
            role,
            display_name: name.into(),
        });
        ty
    }
    fn variant(&mut self, name: &str, cases: &[(&str, Option<Type>)], role: TypeRole) -> Type {
        let ty = Type::Variant(VariantId(self.variants.len()));
        self.variants.push(VariantType {
            name: format!("{name}{}", self.variants.len()),
            span: span(),
            cases: cases
                .iter()
                .map(|(name, payload)| VariantCase {
                    name: (*name).into(),
                    payload: *payload,
                    span: span(),
                })
                .collect(),
        });
        self.metadata.push(TypeMetadata {
            semantics: None,
            nominal: None,
            form: None,
            rule_public: None,
            ty,
            role,
            display_name: name.into(),
        });
        ty
    }
    fn pair(&mut self, a: Type, b: Type) -> Type {
        let key = (a.native_kind(), b.native_kind());
        if let Some(ty) = self.pairs.get(&key) {
            return *ty;
        }
        let ty = self.record("Pair", &[("left", a), ("right", b)], TypeRole::Pair);
        self.pairs.insert(key, ty);
        ty
    }
    fn list(&mut self, element: Type) -> Type {
        if let Some(ty) = self.lists.get(&element.native_kind()) {
            return *ty;
        }
        let ty = Type::Variant(VariantId(self.variants.len()));
        self.variants.push(VariantType {
            name: format!("List{}", self.variants.len()),
            span: span(),
            cases: vec![],
        });
        let link = self.pair(element, ty);
        let Type::Variant(id) = ty else {
            unreachable!()
        };
        self.variants[id.0].cases = vec![
            VariantCase {
                name: "Empty".into(),
                payload: None,
                span: span(),
            },
            VariantCase {
                name: "Cons".into(),
                payload: Some(link),
                span: span(),
            },
        ];
        self.metadata.push(TypeMetadata {
            semantics: None,
            nominal: None,
            form: None,
            rule_public: None,
            ty,
            role: TypeRole::List,
            display_name: "List".into(),
        });
        self.lists.insert(element.native_kind(), ty);
        ty
    }
    fn dictionary(&mut self, key: Type, value: Type) -> Type {
        let pair = self.pair(key, value);
        let list = self.list(pair);
        self.record("Dictionary", &[("entries", list)], TypeRole::Dictionary)
    }
    fn option(&mut self, ty: Type) -> Type {
        self.variant(
            "Option",
            &[("Present", Some(ty)), ("Absent", None)],
            TypeRole::Option,
        )
    }
    fn outcome(&mut self, success: Type, reason: Type) -> Type {
        self.variant(
            "Outcome",
            &[("Perfect", Some(success)), ("Imperfect", Some(reason))],
            TypeRole::Outcome,
        )
    }
    fn nat(&mut self) -> Type {
        self.record("Nat", &[("value", Type::Int)], TypeRole::Nat)
    }
    fn verify(
        self,
        op: CollectionOp,
        args: &[Type],
        out: Type,
    ) -> Result<VerifiedProgram, VerificationError> {
        let s = span();
        let result = Register(args.len());
        let registers = args
            .iter()
            .copied()
            .chain([out])
            .map(|ty| RegisterInfo {
                ty,
                span: s,
                name: None,
            })
            .collect();
        let parameters = args
            .iter()
            .enumerate()
            .map(|(i, ty)| Parameter {
                label: format!("arg{i}"),
                register: Register(i),
                ty: *ty,
                span: s,
            })
            .collect();
        let f = Function {
            name: "operation".into(),
            span: s,
            parameters,
            result_type: out,
            effects: 0,
            registers,
            blocks: vec![Block {
                parameters: vec![],
                instructions: vec![Instruction {
                    destination: result,
                    operation: Operation::Collection {
                        operation: op,
                        arguments: (0..args.len()).map(Register).collect(),
                    },
                    span: s,
                }],
                terminator: Terminator::Return(result),
            }],
        };
        verify_with_metadata(vec![f], self.records, self.variants, self.metadata)
    }
    fn schemas(self) -> Result<VerifiedProgram, VerificationError> {
        verify_with_metadata(vec![], self.records, self.variants, self.metadata)
    }
}

#[derive(Clone)]
struct TreeLayouts {
    layout: Layouts,
    node: Type,
    tree: Type,
    nodes: Type,
    selector: Type,
    selector_result: Type,
    selection_result: Type,
    replacement_result: Type,
    finite: Type,
    finite_result: Type,
}
impl TreeLayouts {
    fn new() -> Self {
        let mut l = Layouts::default();
        let node = l.variant("Node", &[], TypeRole::DataNode);
        let nodes = l.list(node);
        let object = l.dictionary(Type::String, node);
        let finite = l.record(
            "Finite",
            &[("value", Type::Number)],
            TypeRole::FiniteDecimal,
        );
        let Type::Variant(id) = node else {
            unreachable!()
        };
        l.variants[id.0].cases = [
            ("NullNode", None),
            ("BoolNode", Some(Type::Bool)),
            ("NumberNode", Some(finite)),
            ("StringNode", Some(Type::String)),
            ("ListNode", Some(nodes)),
            ("ObjectNode", Some(object)),
        ]
        .into_iter()
        .map(|(name, payload)| VariantCase {
            name: name.into(),
            payload,
            span: span(),
        })
        .collect();
        let tree = l.record("Tree", &[("root", node)], TypeRole::DataTree);
        let nat = l.nat();
        let indexed = l.pair(Type::String, nat);
        let step = l.variant(
            "Step",
            &[
                ("Wildcard", None),
                ("Field", Some(Type::String)),
                ("Indexed", Some(indexed)),
            ],
            TypeRole::SelectorStep,
        );
        let steps = l.list(step);
        let selector = l.record("Selector", &[("steps", steps)], TypeRole::Selector);
        let text = l.record("Text", &[], TypeRole::Text);
        let inline = l.variant("TextInline", &[], TypeRole::RuntimeVariant);
        let inlines = l.list(inline);
        let annotation = l.record(
            "TextAnnotation",
            &[("name", Type::String), ("value", Type::String)],
            TypeRole::RuntimeRecord,
        );
        let annotations = l.list(annotation);
        let reference = l.variant(
            "Option",
            &[("Present", Some(Type::String)), ("Absent", None)],
            TypeRole::Option,
        );
        let provenance = l.record(
            "TextProvenance",
            &[
                ("source", Type::String),
                ("operation", Type::String),
                ("reference", reference),
            ],
            TypeRole::RuntimeRecord,
        );
        let provenance = l.list(provenance);
        let span_record = l.record(
            "TextSpan",
            &[("children", inlines), ("annotations", annotations)],
            TypeRole::RuntimeRecord,
        );
        let Type::Variant(inline_id) = inline else {
            unreachable!()
        };
        l.variants[inline_id.0].cases = [
            ("Literal", Some(Type::String)),
            ("Span", Some(span_record)),
            ("LineBreak", None),
        ]
        .into_iter()
        .map(|(name, payload)| VariantCase {
            name: name.into(),
            payload,
            span: span(),
        })
        .collect();
        let pieces = l.list(text);
        let block = l.variant(
            "TextBlock",
            &[
                ("Paragraph", Some(inlines)),
                ("Section", Some(text)),
                ("Joined", Some(pieces)),
            ],
            TypeRole::RuntimeVariant,
        );
        let content = l.list(block);
        let Type::Record(text_id) = text else {
            unreachable!()
        };
        l.records[text_id.0].fields = [
            ("content", content),
            ("language", Type::String),
            ("annotations", annotations),
            ("provenance", provenance),
        ]
        .into_iter()
        .map(|(name, ty)| RecordField {
            name: name.into(),
            ty,
            span: span(),
        })
        .collect();
        let error = l.record(
            "SelectorError",
            &[("offset", nat), ("explanation", text)],
            TypeRole::SelectorError,
        );
        let selector_issue = l.variant(
            "SelectorIssue",
            &[("Invalid", Some(error))],
            TypeRole::SelectorIssue,
        );
        let selector_result = l.outcome(selector, selector_issue);
        let strings = l.list(Type::String);
        let ambiguous = l.record(
            "Ambiguity",
            &[("count", nat), ("locations", strings)],
            TypeRole::SelectionAmbiguity,
        );
        let selection_issue = l.variant(
            "SelectionIssue",
            &[("Missing", None), ("Ambiguous", Some(ambiguous))],
            TypeRole::SelectionIssue,
        );
        let optional = l.option(node);
        let selection_result = l.outcome(optional, selection_issue);
        let replacement_result = l.outcome(tree, selection_issue);
        let json_issue = l.variant(
            "JsonIssue",
            &[
                ("NonTerminatingNumber", None),
                ("MalformedSyntax", None),
                ("DuplicateKey", None),
                ("UnsupportedValue", None),
            ],
            TypeRole::JsonIssue,
        );
        let finite_result = l.outcome(finite, json_issue);
        let function = l.variant("Callback", &[("Invalid", None)], TypeRole::Function);
        l.record("Codec", &[("decode", function)], TypeRole::Codec);
        l.record(
            "Schema",
            &[
                ("name", Type::String),
                ("version", Type::String),
                ("check", function),
            ],
            TypeRole::TreeSchema,
        );
        l.record(
            "ValidatedTree",
            &[
                ("value", tree),
                ("schema_name", Type::String),
                ("schema_version", Type::String),
            ],
            TypeRole::ValidatedTree,
        );
        let diagnostic = l.record(
            "SchemaDiagnostic",
            &[
                ("location", Type::String),
                ("expected", Type::String),
                ("actual", Type::String),
            ],
            TypeRole::SchemaDiagnostic,
        );
        l.variant(
            "SchemaIssue",
            &[("Mismatch", Some(diagnostic))],
            TypeRole::SchemaIssue,
        );
        Self {
            layout: l,
            node,
            tree,
            nodes,
            selector,
            selector_result,
            selection_result,
            replacement_result,
            finite,
            finite_result,
        }
    }
    fn operations(&self) -> Vec<(CollectionOp, Vec<Type>, Type)> {
        vec![
            (
                CollectionOp::FiniteDecimal,
                vec![Type::Number],
                self.finite_result,
            ),
            (
                CollectionOp::CompileSelector,
                vec![Type::String],
                self.selector_result,
            ),
            (
                CollectionOp::SelectNodes,
                vec![self.tree, self.selector],
                self.nodes,
            ),
            (
                CollectionOp::SelectOne,
                vec![self.tree, self.selector],
                self.selection_result,
            ),
            (
                CollectionOp::ReplaceOne,
                vec![self.tree, self.selector, self.node],
                self.replacement_result,
            ),
        ]
    }
}
#[test]
fn complete_recursive_tree_layout_and_all_operations_verify() {
    let fixture = TreeLayouts::new();
    assert!(fixture.layout.clone().schemas().is_ok());
    for (op, args, out) in fixture.operations() {
        let verified = fixture.layout.clone().verify(op, &args, out);
        assert!(verified.is_ok(), "{op:?}: {verified:?}");
        let mut reordered = fixture.layout.clone();
        reordered.metadata.reverse();
        assert!(reordered.verify(op, &args, out).is_ok());
    }
}
#[test]
fn each_tree_operation_rejects_wrong_arity_arguments_and_result() {
    let fixture = TreeLayouts::new();
    let wrong = [
        Type::Int,
        Type::String,
        Type::Number,
        Type::Bool,
        Type::Unit,
        fixture.node,
        fixture.tree,
        fixture.selector,
        fixture.nodes,
        fixture.finite,
    ];
    for (op, args, out) in fixture.operations() {
        let mut extra = args.clone();
        extra.push(Type::Unit);
        assert!(fixture.layout.clone().verify(op, &extra, out).is_err());
        assert!(
            fixture
                .layout
                .clone()
                .verify(op, &args[..args.len() - 1], out)
                .is_err()
        );
        for substitute in wrong {
            if substitute != out {
                assert!(
                    fixture
                        .layout
                        .clone()
                        .verify(op, &args, substitute)
                        .is_err(),
                    "{op:?} accepted result {substitute:?}"
                );
            }
            for index in 0..args.len() {
                if substitute == args[index] {
                    continue;
                }
                let mut changed = args.clone();
                changed[index] = substitute;
                assert!(
                    fixture.layout.clone().verify(op, &changed, out).is_err(),
                    "{op:?} accepted argument {index}: {substitute:?}"
                );
            }
        }
    }
}
#[test]
fn tree_record_fields_and_case_payloads_are_checked_recursively() {
    let fixture = TreeLayouts::new();
    for (index, record) in fixture.layout.records.iter().enumerate() {
        for field in 0..record.fields.len() {
            let mut wrong = fixture.layout.clone();
            wrong.records[index].fields[field].ty = Type::Unit;
            assert!(
                wrong.schemas().is_err(),
                "accepted changed field {index}/{field}"
            );
        }
    }
    for (index, variant) in fixture.layout.variants.iter().enumerate() {
        for case in 0..variant.cases.len() {
            let mut wrong = fixture.layout.clone();
            wrong.variants[index].cases[case].payload = variant.cases[case]
                .payload
                .map_or(Some(Type::Unit), |_| None);
            assert!(
                wrong.schemas().is_err(),
                "accepted changed payload {index}/{case}"
            );
        }
    }
}
#[test]
fn malformed_roles_do_not_panic_during_verification() {
    let fixture = TreeLayouts::new();
    let mut checked = 0;
    for (i, meta) in fixture.layout.metadata.iter().enumerate() {
        for role_code in 0..=32 {
            let replacement = TypeRole::from_code(role_code).unwrap();
            if replacement == meta.role {
                continue;
            }
            let mut changed = fixture.layout.clone();
            changed.metadata[i].role = replacement;
            let observed = std::panic::catch_unwind(|| changed.schemas());
            assert!(
                observed.is_ok(),
                "panicked for type {:?}, role {replacement:?}",
                meta.ty
            );
            checked += 1;
        }
    }
    assert!(checked > 1000);
}
#[test]
fn type_names_and_display_labels_do_not_change_tree_component_identity() {
    let fixture = TreeLayouts::new();
    let mut wrong = fixture.layout.clone();
    let Type::Record(tree_id) = fixture.tree else {
        unreachable!()
    };
    wrong.records[tree_id.0].fields[0].ty = fixture.selector;
    let expected_name = wrong
        .metadata
        .iter()
        .find(|m| m.ty == fixture.node)
        .unwrap()
        .display_name
        .clone();
    wrong
        .metadata
        .iter_mut()
        .find(|m| m.ty == fixture.selector)
        .unwrap()
        .display_name = expected_name;
    assert!(wrong.schemas().is_err());
}
