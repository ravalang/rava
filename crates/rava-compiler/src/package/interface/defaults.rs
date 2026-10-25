//! Default values in public interfaces, without source positions or intermediate JSON trees.
use super::*;
use crate::standard_intrinsics::Calls;
use serde::{Serialize, Serializer, ser::SerializeMap};

pub(super) struct Literal<'a> {
    pub value: &'a ast::Expr,
    pub calls: Option<&'a Calls>,
}
impl Serialize for Literal<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use ast::ExprKind as E;
        let mut map = serializer.serialize_map(None)?;
        match &self.value.kind {
            E::String(s) => map.serialize_entry("string", s)?,
            E::Integer(s) => map.serialize_entry("integer", s)?,
            E::Number(s) => map.serialize_entry("number", s)?,
            E::Bool(b) => map.serialize_entry("bool", b)?,
            E::Unit => map.serialize_entry("unit", &true)?,
            E::List(items) if items.is_empty() => map.serialize_entry("empty_list", &true)?,
            E::Narrative(n) if matches!(n.as_ref(), ast::NarrativeExpr::Text(_)) => {
                let ast::NarrativeExpr::Text(s) = n.as_ref() else {
                    unreachable!()
                };
                map.serialize_entry("text", s)?;
            }
            E::Unary(op @ (ast::Unary::Plus | ast::Unary::Negate), value) => {
                map.serialize_entry(
                    if *op == ast::Unary::Plus {
                        "positive"
                    } else {
                        "negative"
                    },
                    &Literal {
                        value,
                        calls: self.calls,
                    },
                )?;
            }
            E::Constructor(case) if case.payload.is_none() => {
                if let Some((owner, name)) = case.name.rsplit_once('.') {
                    map.serialize_entry("case", name)?;
                    if let Some(origin) = self.calls.and_then(|calls| calls.declarations.get(owner))
                    {
                        map.serialize_entry("owner", &origin.key)?;
                    } else {
                        map.serialize_entry("owner", owner)?;
                    }
                } else {
                    map.serialize_entry("case", &case.name)?;
                }
            }
            _ => {
                return Err(serde::ser::Error::custom(
                    "a default must be a constant literal or payload-free case",
                ));
            }
        }
        map.end()
    }
}
