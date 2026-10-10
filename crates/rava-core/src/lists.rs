//! Compiler-lowered List operations. These codes are never runtime instructions.
use crate::resources::Operation;

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "prepend",
        code: 236,
        parameters: &[("value", "T"), ("to", "List<T>")],
        result: "List<T>",
        effects: 0,
    },
    Operation {
        name: "reverse",
        code: 237,
        parameters: &[("in", "List<T>")],
        result: "List<T>",
        effects: 0,
    },
];

#[cfg(test)]
mod tests {
    #[test]
    fn compiler_only_codes_are_refused_as_runtime_operations() {
        for operation in super::OPERATIONS {
            assert!(crate::CollectionOp::from_code(operation.code).is_err());
        }
    }
}
