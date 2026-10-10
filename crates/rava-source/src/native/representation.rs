//! The representation closure of one adapter operation (Design 61 section 4):
//! every value type reachable from the operation's signature with the layout
//! generated bindings use, in first-encounter order (parameters in signature
//! order, then the result; fields, cases and elements in declaration order; a
//! type already listed is not walked again). Its digest is the descriptor
//! operation's `representation`.
use super::*;

pub const REPRESENTATION_SCHEMA: &str = "rava.native.representation";
pub const MAX_REPRESENTATION_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Representation {
    pub schema: String,
    pub version: u64,
    pub signature: Signature,
    pub types: Vec<TypeLayout>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeLayout {
    #[serde(rename = "type")]
    pub value_type: ClosedType,
    pub layout: Layout,
}

/// The SDK representation of one value type (Design 61 section 4's table).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Layout {
    Unit,
    Bool,
    Int,
    Number,
    String,
    Bytes,
    Natural,
    Index,
    Position,
    List { element: ClosedType },
    Tuple { elements: Vec<ClosedType> },
    Record { fields: Vec<LabelledType> },
    Variant { cases: Vec<VariantCase> },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariantCase {
    pub name: String,
    #[serde(deserialize_with = "present")]
    pub payload: Option<ClosedType>,
}

impl Representation {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (representation, digest): (Self, Digest) =
            read_record(bytes, MAX_REPRESENTATION_BYTES, REPRESENTATION_SCHEMA)?;
        representation.check()?;
        Ok((representation, digest))
    }

    pub fn encode(&self) -> Result<(Vec<u8>, Digest), NativeError> {
        self.check()?;
        encode_with_digest(self, MAX_REPRESENTATION_BYTES)
    }

    /// The layout of a listed value type.
    pub fn layout(&self, value_type: &ClosedType) -> Option<&Layout> {
        self.types
            .iter()
            .find(|entry| &entry.value_type == value_type)
            .map(|entry| &entry.layout)
    }

    /// Every value type in the signature and in each layout is listed exactly
    /// once, so the closure is complete.
    pub fn check(&self) -> Result<(), NativeError> {
        let mut listed = std::collections::BTreeSet::new();
        for entry in &self.types {
            check(matches!(entry.value_type, ClosedType::Value { .. }), || {
                "a representation lists value types only".into()
            })?;
            check(listed.insert(&entry.value_type), || {
                "a representation lists a type twice".into()
            })?;
        }
        let mut referenced = Vec::new();
        for parameter in &self.signature.parameters {
            values(&parameter.value_type, &mut referenced);
        }
        values(&self.signature.result, &mut referenced);
        for entry in &self.types {
            match &entry.layout {
                Layout::List { element } => values(element, &mut referenced),
                Layout::Tuple { elements } => {
                    for element in elements {
                        values(element, &mut referenced);
                    }
                }
                Layout::Record { fields } => {
                    for field in fields {
                        values(&field.value_type, &mut referenced);
                    }
                }
                Layout::Variant { cases } => {
                    for payload in cases.iter().filter_map(|case| case.payload.as_ref()) {
                        values(payload, &mut referenced);
                    }
                }
                _ => {}
            }
        }
        for value in referenced {
            check(listed.contains(value), || {
                "a representation omits a reachable type".into()
            })?;
        }
        Ok(())
    }
}

/// The value types a closed type mentions directly: itself, or a callback's
/// parameters and result.
fn values<'a>(value: &'a ClosedType, out: &mut Vec<&'a ClosedType>) {
    match value {
        ClosedType::Value { .. } => out.push(value),
        ClosedType::Callback {
            parameters, result, ..
        } => {
            for parameter in parameters {
                values(&parameter.value_type, out);
            }
            values(result, out);
        }
    }
}
