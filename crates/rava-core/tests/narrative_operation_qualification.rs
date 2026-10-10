//! Independent carrier-layout and collection-operation verification cases.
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
    fn set(&mut self, element: Type) -> Type {
        let list = self.list(element);
        self.record("Set", &[("values", list)], TypeRole::Set)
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

#[test]
fn every_collection_operation_accepts_its_precise_contract() {
    let mut l = Layouts::default();
    let ints = l.list(Type::Int);
    let strings = l.list(Type::String);
    let set = l.set(Type::Int);
    let dict = l.dictionary(Type::Int, Type::String);
    let pair = l.pair(Type::Int, Type::String);
    let entries = l.list(pair);
    let nat = l.nat();
    let opt = l.option(Type::String);
    let duplicate = l.record(
        "DuplicateKey",
        &[("key", Type::Int)],
        TypeRole::DuplicateKey,
    );
    let checked = l.outcome(dict, duplicate);
    let group = l.record(
        "Group",
        &[("key", Type::Int), ("items", strings)],
        TypeRole::Group,
    );
    let groups = l.list(group);
    let cases = [
        (CollectionOp::SetFromList, vec![ints], set),
        (CollectionOp::DictionaryFromPairs, vec![entries], dict),
        (CollectionOp::CheckedDictionary, vec![entries], checked),
        (CollectionOp::SetUnion, vec![set, set], set),
        (CollectionOp::SetIntersection, vec![set, set], set),
        (CollectionOp::SetDifference, vec![set, set], set),
        (CollectionOp::Contains, vec![Type::Int, set], Type::Bool),
        (CollectionOp::Size, vec![dict], nat),
        (CollectionOp::SetValues, vec![set], ints),
        (CollectionOp::OrderedValues, vec![set], ints),
        (CollectionOp::OrderedEntries, vec![dict], entries),
        (CollectionOp::DictionaryLookup, vec![Type::Int, dict], opt),
        (CollectionOp::SortAscending, vec![entries], strings),
        (CollectionOp::SortDescending, vec![entries], strings),
        (CollectionOp::Group, vec![entries], groups),
        (CollectionOp::Unique, vec![entries], strings),
        (CollectionOp::Take, vec![ints, nat], ints),
    ];
    for (operation, arguments, result) in cases {
        let verified = l.clone().verify(operation, &arguments, result);
        assert!(verified.is_ok(), "{operation:?}: {verified:?}");
        let mut reverse = l.clone();
        reverse.metadata.reverse();
        assert!(reverse.verify(operation, &arguments, result).is_ok());
        assert!(l.clone().verify(operation, &[], result).is_err());
        let mut extra = arguments.clone();
        extra.push(Type::Unit);
        assert!(l.clone().verify(operation, &extra, result).is_err());
    }
}

#[test]
fn element_type_mismatches_are_rejected_before_execution() {
    let mut l = Layouts::default();
    let ints = l.list(Type::Int);
    let strings = l.list(Type::String);
    let intset = l.set(Type::Int);
    let stringset = l.set(Type::String);
    let nat = l.nat();
    for (operation, args, out) in [
        (CollectionOp::SetFromList, vec![ints], stringset),
        (CollectionOp::SetUnion, vec![intset, stringset], intset),
        (
            CollectionOp::Contains,
            vec![Type::String, intset],
            Type::Bool,
        ),
        (CollectionOp::OrderedValues, vec![intset], strings),
        (CollectionOp::Take, vec![ints, nat], strings),
        (CollectionOp::Take, vec![ints, Type::Int], ints),
        (CollectionOp::Size, vec![ints], Type::Int),
    ] {
        assert!(
            l.clone().verify(operation, &args, out).is_err(),
            "{operation:?}"
        );
    }
}

#[test]
fn decorated_rows_preserve_key_and_output_element_types() {
    let mut l = Layouts::default();
    let pairs = l.pair(Type::Int, Type::String);
    let rows = l.list(pairs);
    let wrong = l.list(Type::Int);
    let correct = l.list(Type::String);
    for operation in [
        CollectionOp::SortAscending,
        CollectionOp::SortDescending,
        CollectionOp::Unique,
    ] {
        let verified = l.clone().verify(operation, &[rows], correct);
        assert!(verified.is_ok(), "{operation:?}: {verified:?}");
        assert!(l.clone().verify(operation, &[rows], wrong).is_err());
    }
    let wrong_group = l.record(
        "Group",
        &[("key", Type::String), ("items", correct)],
        TypeRole::Group,
    );
    let groups = l.list(wrong_group);
    assert!(l.verify(CollectionOp::Group, &[rows], groups).is_err());
}

#[test]
fn dictionary_lookup_and_checked_construction_preserve_value_and_key_types() {
    let mut l = Layouts::default();
    let dict = l.dictionary(Type::Int, Type::String);
    let wrong = l.option(Type::Int);
    let right = l.option(Type::String);
    assert!(
        l.clone()
            .verify(CollectionOp::DictionaryLookup, &[Type::String, dict], right)
            .is_err()
    );
    assert!(
        l.clone()
            .verify(CollectionOp::DictionaryLookup, &[Type::Int, dict], wrong)
            .is_err()
    );
    let pair = l.pair(Type::Int, Type::String);
    let entries = l.list(pair);
    let issue = l.record(
        "DuplicateKey",
        &[("key", Type::String)],
        TypeRole::DuplicateKey,
    );
    let checked = l.outcome(dict, issue);
    assert!(
        l.verify(CollectionOp::CheckedDictionary, &[entries], checked)
            .is_err()
    );
}

#[test]
fn ordered_views_require_an_ordered_element_or_key() {
    let mut l = Layouts::default();
    let values = l.list(Type::Int);
    let set = l.set(values);
    let listlist = l.list(values);
    assert!(
        l.clone()
            .verify(CollectionOp::OrderedValues, &[set], listlist)
            .is_err()
    );
    let dict = l.dictionary(values, Type::String);
    let pair = l.pair(values, Type::String);
    let entries = l.list(pair);
    assert!(
        l.verify(CollectionOp::OrderedEntries, &[dict], entries)
            .is_err()
    );
}

#[test]
fn narrative_role_names_and_storage_kinds_are_checked() {
    for (role, fields) in [
        (TypeRole::Set, vec![("entries", Type::Int)]),
        (TypeRole::Set, vec![("values", Type::Int)]),
        (TypeRole::Dictionary, vec![("entries", Type::String)]),
        (
            TypeRole::Group,
            vec![("key", Type::Int), ("items", Type::Int)],
        ),
        (
            TypeRole::Assessment,
            vec![("value", Type::Int), ("concerns", Type::Int)],
        ),
        (TypeRole::Text, vec![("content", Type::Int)]),
        (TypeRole::RuleViolation, vec![("subject", Type::Int)]),
    ] {
        let mut l = Layouts::default();
        l.record("Broken", &fields, role);
        assert!(l.schemas().is_err(), "{role:?}");
    }
}

#[test]
fn collection_operation_codes_are_closed_and_round_trip() {
    for value in 1..=17 {
        let op = CollectionOp::from_code(value).unwrap();
        assert_eq!(op as u32, value);
    }
    for invalid in [0, 1024, u32::MAX] {
        assert!(CollectionOp::from_code(invalid).is_err());
    }
}
