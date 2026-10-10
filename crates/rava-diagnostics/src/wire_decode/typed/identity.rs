//! Explicit construction of the existing derived-serde identity schema.
use super::*;
use rava_source::identity::{PublicCaseIdentity, PublicOperationIdentity, PublicTypeIdentity};

struct Fields<'a, 'keys> {
    value: &'a Value,
    expected: &'keys [&'keys str],
}
fn fields<'a, 'keys>(
    value: &'a Value,
    expected: &'keys [&'keys str],
) -> Result<Fields<'a, 'keys>, ReadError> {
    match value {
        Value::Object(object)
            if object.len() == expected.len()
                && expected.iter().all(|key| object.contains_key(*key)) => {}
        Value::Array(array) if array.len() == expected.len() => {}
        _ => return Err(WireError::Malformed.into()),
    }
    Ok(Fields { value, expected })
}
impl Fields<'_, '_> {
    fn read<T: Field>(&self, key: &str, budget: &mut Budget) -> Result<T, ReadError> {
        let value = match self.value {
            Value::Object(object) => object.get(key),
            Value::Array(array) => self
                .expected
                .iter()
                .position(|name| *name == key)
                .and_then(|i| array.get(i)),
            _ => None,
        }
        .ok_or(WireError::Malformed)?;
        T::read(value, budget)
    }
}
fn tag<'a>(value: &'a Value, key: &str) -> Result<&'a str, ReadError> {
    let value = match value {
        Value::Array(array) => array.first(),
        _ => value.get(key),
    };
    value
        .and_then(Value::as_str)
        .ok_or(WireError::Malformed.into())
}
impl Field for ModuleIdentity {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        Ok(match tag(value, "origin")? {
            "project" => {
                let fields = fields(value, &["origin", "domain"])?;
                Self::Project {
                    domain: fields.read("domain", budget)?,
                }
            }
            "local" | "published" => {
                let fields = fields(value, &["origin", "instance", "domain"])?;
                let instance = fields.read("instance", budget)?;
                let domain = fields.read("domain", budget)?;
                if tag(value, "origin")? == "local" {
                    Self::Local { instance, domain }
                } else {
                    Self::Published { instance, domain }
                }
            }
            "standalone" => {
                let fields = fields(value, &["origin", "domain"])?;
                Self::Standalone {
                    domain: fields.read("domain", budget)?,
                }
            }
            "core" => {
                let fields = fields(value, &["origin", "catalog_digest"])?;
                Self::Core {
                    catalog_digest: fields.read("catalog_digest", budget)?,
                }
            }
            "standard" => {
                let fields = fields(value, &["origin", "bundle_digest", "domain"])?;
                Self::Standard {
                    bundle_digest: fields.read("bundle_digest", budget)?,
                    domain: fields.read("domain", budget)?,
                }
            }
            _ => return Err(WireError::Malformed.into()),
        })
    }
}
impl Field for SymbolKey {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        let fields = fields(value, &["module", "kind", "name"])?;
        Ok(Self {
            module: fields.read("module", budget)?,
            kind: fields.read("kind", budget)?,
            name: fields.read("name", budget)?,
        })
    }
}
impl Field for InlineParameter {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        let fields = fields(value, &["label", "type"])?;
        Ok(Self {
            label: fields.read("label", budget)?,
            ty: fields.read("type", budget)?,
        })
    }
}
impl Field for InlineType {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        if budget.depth >= MAX_DEPTH {
            return Err(WireError::Malformed.into());
        }
        budget.depth += 1;
        let result = inline(value, budget);
        budget.depth -= 1;
        result
    }
}
fn inline(value: &Value, budget: &mut Budget) -> Result<InlineType, ReadError> {
    Ok(match tag(value, "kind")? {
        "named" => {
            let fields = fields(value, &["kind", "declaration", "arguments", "opaque"])?;
            InlineType::Named {
                declaration: fields.read("declaration", budget)?,
                arguments: fields.read("arguments", budget)?,
                opaque: fields.read("opaque", budget)?,
            }
        }
        "parameter" => {
            let fields = fields(value, &["kind", "owner", "ordinal"])?;
            InlineType::Parameter {
                owner: fields.read("owner", budget)?,
                ordinal: fields.read("ordinal", budget)?,
            }
        }
        "function" => {
            let fields = fields(value, &["kind", "parameters", "result", "effects"])?;
            InlineType::Function {
                parameters: fields.read("parameters", budget)?,
                result: fields.read("result", budget)?,
                effects: fields.read("effects", budget)?,
            }
        }
        "validated" => {
            let fields = fields(value, &["kind", "value", "rule", "fingerprint"])?;
            InlineType::Validated {
                value: fields.read("value", budget)?,
                rule: fields.read("rule", budget)?,
                fingerprint: fields.read("fingerprint", budget)?,
            }
        }
        "opaque" => {
            let fields = fields(value, &["kind", "token"])?;
            InlineType::Opaque {
                token: fields.read("token", budget)?,
            }
        }
        _ => return Err(WireError::Malformed.into()),
    })
}
impl Field for PublicTypeIdentity {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        let fields = fields(value, &["snapshot", "form"])?;
        Ok(Self {
            snapshot: fields.read("snapshot", budget)?,
            form: fields.read("form", budget)?,
        })
    }
}
macro_rules! key_identity {
    ($($ty:ty),+ $(,)?) => { $(impl Field for $ty {
        fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
            let fields = fields(value, &["snapshot", "key"])?;
            Ok(Self { snapshot: fields.read("snapshot", budget)?, key: fields.read("key", budget)? })
        }
    })+ };
}
key_identity!(PublicCaseIdentity, PublicOperationIdentity);
