//! Surface operation identities shared by both execution engines.
use crate::{CollectionOp, Operation};
impl Operation {
    pub fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::Adapter { .. } => "call a native adapter",
            Self::Tasks { .. } => "run tasks",
            Self::Workers { .. } => "run workers",
            Self::HttpServe { .. } => "serve HTTP",
            Self::Collection { operation, .. } => operation.diagnostic_name(),
            Self::ConstructVariant { .. } => "construct a case",
            Self::IsCase { .. } => "match a case",
            Self::VariantPayload { .. } => "read a case payload",
            Self::ConstructRecord { .. } => "construct a record",
            Self::ProjectField { .. } => "read a field",
            Self::BeginScope => "enter a scope",
            Self::RenewScope(_) => "continue a loop",
            Self::EndScope(_) => "leave a scope",
            Self::BeginSemanticWork => "begin comparison work",
            Self::SemanticWorkTick => "continue comparison work",
            Self::EndSemanticWork => "end comparison work",
            Self::String(_) => "String literal",
            Self::Concatenate(..) => "concatenate",
            Self::Integer { .. } => "Int literal",
            Self::Number { .. } => "Number literal",
            Self::AsNumber(_) => "as number",
            Self::Bool(_) => "Bool literal",
            Self::Unit => "Unit value",
            Self::Negate(_) => "negate",
            Self::Not(_) => "not",
            Self::Add(..) => "plus",
            Self::Subtract(..) => "minus",
            Self::Multiply(..) => "times",
            Self::Divide(..) => "divided by",
            Self::Compare(..) => "compare",
            Self::Call { .. } => "call",
        }
    }
}

impl CollectionOp {
    /// The operation a diagnostic names: the public call where the library
    /// spells one (Design 75 decision 5: `unique values`, not `set from
    /// list`), otherwise the construct that lowers to it.
    pub fn diagnostic_name(self) -> &'static str {
        use CollectionOp::*;
        match self {
            SetFromList => "unique values",
            DictionaryFromPairs => "dictionary from pairs",
            CheckedDictionary => "checked dictionary",
            SetUnion => "combined sets",
            SetIntersection => "shared values",
            SetDifference => "excluding values",
            Contains => "contains",
            Size => "size",
            SetValues => "set values",
            OrderedValues => "ordered values",
            OrderedEntries => "ordered entries",
            DictionaryLookup => "dictionary lookup",
            SortAscending => "sort ascending",
            SortDescending => "sort descending",
            Group => "group",
            Unique => "unique",
            Take => "take",
            FiniteDecimal => "finite decimal",
            CompileSelector => "compile selector",
            SelectNodes => "select nodes",
            SelectOne => "select one",
            ReplaceOne => "replace one",
            TemporalNanos => "temporal nanoseconds",
            JsonFromNode => "json from node",
            JsonRoot => "json root",
            ParseJson => "parse json",
            RenderJson => "render json",
            RenderCanonicalJson => "render canonical json",
            _ => {
                crate::resources::OPERATIONS
                    .iter()
                    .chain(crate::strings::OPERATIONS)
                    .chain(crate::arguments::OPERATIONS)
                    .chain(crate::codec::OPERATIONS)
                    .chain(crate::random::OPERATIONS)
                    .chain(crate::environment::OPERATIONS)
                    .chain(crate::io::OPERATIONS)
                    .chain(crate::io::TEST_OPERATIONS)
                    .chain(crate::work::OPERATIONS)
                    .chain([&crate::work::RUN_WORKERS])
                    .chain(crate::security::OPERATIONS)
                    .chain(crate::bytes::OPERATIONS)
                    .chain(crate::binary::OPERATIONS)
                    .chain(crate::patterns::OPERATIONS)
                    .chain(crate::protocols::OPERATIONS)
                    .chain(crate::csv::OPERATIONS)
                    .chain(crate::toml::OPERATIONS)
                    .chain(crate::files::OPERATIONS)
                    .chain(crate::console::OPERATIONS)
                    .chain(crate::httpclient::OPERATIONS)
                    .chain(crate::httpserver::OPERATIONS)
                    .chain([&crate::httpserver::SERVE])
                    .chain(crate::database::OPERATIONS)
                    .chain(crate::decisions::OPERATIONS)
                    .chain(crate::time::OPERATIONS)
                    .chain(crate::texts::OPERATIONS)
                    .chain(crate::summaries::OPERATIONS)
                    .chain(crate::lists::OPERATIONS)
                    .chain(crate::statistics::OPERATIONS)
                    .chain(crate::mathematics::OPERATIONS)
                    .find(|o| o.code == self as u32)
                    .expect("registered runtime operation")
                    .name
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_collection_operation_has_a_surface_identity() {
        for code in 0..=471 {
            if let Ok(op) = super::CollectionOp::from_code(code) {
                assert!(!op.diagnostic_name().is_empty());
                assert!(op.arity() <= 5, "native collection entry capacity: {op:?}");
            }
        }
    }
}
