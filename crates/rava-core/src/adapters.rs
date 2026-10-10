//! Verified adapter tables (Design 61 section 3). An adapter call names a
//! table index and an operation index, never a symbol or address. The table
//! carries each admitted operation's checked signature and the adapter set
//! digest that native entry code and the reference runner check before use.
use super::*;
use crate::verification::Check as V;

/// Design 61 tooling ceilings for one composed adapter set.
pub const MAX_ADAPTERS: usize = 256;
pub const MAX_OPERATIONS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterTable {
    /// The AdapterSetDigest: lowercase SHA-256 hexadecimal.
    pub digest: String,
    /// A qualification campaign's composition uses the distinct
    /// `rava_adapter_qualification_<digest>` guard (Design 61 section 2).
    pub qualification: bool,
    pub adapters: Vec<AdapterSignatures>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterSignatures {
    /// The owner module's canonical identity and the adapter key, for evidence.
    pub owner: String,
    pub key: String,
    pub operations: Vec<AdapterOperation>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterOperation {
    pub key: String,
    /// The core signature, recorded for every operation the program calls.
    pub signature: Option<CoreSignature>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreSignature {
    pub parameters: Vec<(String, Type)>,
    pub result: Type,
}

/// A scoped callback argument of an adapter call: its index among the call's
/// arguments and the closure dispatch function the engines run it with. The
/// dispatch function takes the closure first, then the callback's parameters
/// in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdapterCallback {
    pub argument: u32,
    pub function: FunctionId,
}

/// One adapter of a composed set, before a program's calls give its
/// operations core signatures: the owner, the adapter key, and each operation's
/// key and parameter labels in operation order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterLayout {
    pub owner: String,
    pub key: String,
    pub operations: Vec<(String, Vec<String>)>,
}

impl AdapterTable {
    /// The guard symbol entry code calls before module initialization.
    pub fn guard(&self) -> String {
        if self.qualification {
            format!("rava_adapter_qualification_{}", self.digest)
        } else {
            format!("rava_adapter_set_{}", self.digest)
        }
    }
    pub fn operation(&self, adapter: u32, operation: u32) -> Option<&AdapterOperation> {
        self.adapters
            .get(adapter as usize)
            .and_then(|signatures| signatures.operations.get(operation as usize))
    }
    fn check(&self) -> Result<(), VerificationError> {
        let digest = self.digest.len() == 64
            && self
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !digest
            || self.adapters.is_empty()
            || self.adapters.len() > MAX_ADAPTERS
            || self
                .adapters
                .iter()
                .any(|a| a.operations.is_empty() || a.operations.len() > MAX_OPERATIONS)
        {
            return Err(err(V::AdapterTableInvalid));
        }
        Ok(())
    }
}

impl VerifiedProgram {
    /// Attach the adapter table after checking every adapter call against it:
    /// existing indexes, the exact parameter types in order and the result
    /// type of the destination register.
    pub fn with_adapters(mut self, table: AdapterTable) -> Result<Self, VerificationError> {
        table.check()?;
        for function in &self.functions {
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                let Operation::Adapter {
                    adapter,
                    operation,
                    arguments,
                    ..
                } = &instruction.operation
                else {
                    continue;
                };
                let at = |check| err(check).at(instruction.span).in_function(&function.name);
                let signature = table
                    .operation(*adapter, *operation)
                    .and_then(|operation| operation.signature.as_ref())
                    .ok_or_else(|| at(V::AdapterIndexOutOfRange))?;
                if arguments.len() != signature.parameters.len()
                    || arguments
                        .iter()
                        .zip(&signature.parameters)
                        .any(|(register, (_, ty))| {
                            function.registers.get(register.0).map(|r| r.ty) != Some(*ty)
                        })
                {
                    return Err(at(V::AdapterArgumentMismatch));
                }
                if function
                    .registers
                    .get(instruction.destination.0)
                    .map(|r| r.ty)
                    != Some(signature.result)
                {
                    return Err(at(V::AdapterResultMismatch));
                }
            }
        }
        self.adapters = Some(table);
        Ok(self)
    }

    /// The table of a composed set for this program: every operation this
    /// program calls gets the core signature of its call sites, which must
    /// agree with each other and with the operation's labels.
    pub fn adapter_table(
        &self,
        digest: String,
        qualification: bool,
        layouts: Vec<AdapterLayout>,
    ) -> Result<AdapterTable, VerificationError> {
        let mut adapters: Vec<AdapterSignatures> = layouts
            .into_iter()
            .map(|layout| AdapterSignatures {
                owner: layout.owner,
                key: layout.key,
                operations: layout
                    .operations
                    .into_iter()
                    .map(|(key, labels)| AdapterOperation {
                        key,
                        signature: Some(CoreSignature {
                            parameters: labels
                                .into_iter()
                                .map(|label| (label, Type::Unit))
                                .collect(),
                            result: Type::Unit,
                        }),
                    })
                    .collect(),
            })
            .collect();
        let mut called = BTreeSet::new();
        for function in &self.functions {
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                let Operation::Adapter {
                    adapter,
                    operation,
                    arguments,
                    ..
                } = &instruction.operation
                else {
                    continue;
                };
                let at = |check| err(check).at(instruction.span).in_function(&function.name);
                let entry = adapters
                    .get_mut(*adapter as usize)
                    .and_then(|signatures| signatures.operations.get_mut(*operation as usize))
                    .ok_or_else(|| at(V::AdapterIndexOutOfRange))?;
                let signature = entry.signature.as_mut().expect("layout signature");
                let types: Vec<Type> = arguments
                    .iter()
                    .map(|register| function.registers.get(register.0).map(|r| r.ty))
                    .collect::<Option<_>>()
                    .ok_or_else(|| at(V::AdapterArgumentMismatch))?;
                let result = function
                    .registers
                    .get(instruction.destination.0)
                    .map(|r| r.ty)
                    .ok_or_else(|| at(V::AdapterResultMismatch))?;
                if types.len() != signature.parameters.len() {
                    return Err(at(V::AdapterArgumentMismatch));
                }
                if called.insert((*adapter, *operation)) {
                    for ((_, ty), argument) in signature.parameters.iter_mut().zip(&types) {
                        *ty = *argument;
                    }
                    signature.result = result;
                } else if signature
                    .parameters
                    .iter()
                    .map(|(_, ty)| *ty)
                    .ne(types.iter().copied())
                {
                    return Err(at(V::AdapterArgumentMismatch));
                } else if signature.result != result {
                    return Err(at(V::AdapterResultMismatch));
                }
            }
        }
        for (adapter, signatures) in adapters.iter_mut().enumerate() {
            for (operation, entry) in signatures.operations.iter_mut().enumerate() {
                if !called.contains(&(adapter as u32, operation as u32)) {
                    entry.signature = None;
                }
            }
        }
        Ok(AdapterTable {
            digest,
            qualification,
            adapters,
        })
    }

    /// Engines call this before running: an adapter call needs a table.
    pub fn check_adapter_calls(&self) -> Result<(), VerificationError> {
        if self.adapters.is_some() {
            return Ok(());
        }
        for function in &self.functions {
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                if matches!(instruction.operation, Operation::Adapter { .. }) {
                    return Err(err(V::AdapterCallWithoutTable)
                        .at(instruction.span)
                        .in_function(&function.name));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};

    fn span() -> Span {
        SourceStore::default()
            .add("core", b"", SourceLimit::default())
            .unwrap()
            .span(0..0)
            .unwrap()
    }
    /// `main` computes 41 and calls adapter 0, operation 0 with it.
    fn calling(adapter: u32, operation: u32, result: Type) -> Function {
        let s = span();
        let register = |ty| RegisterInfo {
            ty,
            span: s,
            name: None,
        };
        Function {
            name: "main".into(),
            span: s,
            parameters: vec![],
            result_type: result,
            effects: 0,
            registers: vec![register(Type::Int), register(result)],
            blocks: vec![Block {
                parameters: vec![],
                instructions: vec![
                    Instruction {
                        destination: Register(0),
                        operation: Operation::Integer {
                            radix: 10,
                            digits: "41".into(),
                        },
                        span: s,
                    },
                    Instruction {
                        destination: Register(1),
                        operation: Operation::Adapter {
                            adapter,
                            operation,
                            arguments: vec![Register(0)],
                            callbacks: vec![],
                        },
                        span: s,
                    },
                ],
                terminator: Terminator::Return(Register(1)),
            }],
        }
    }
    fn table() -> AdapterTable {
        AdapterTable {
            digest: "a".repeat(64),
            qualification: false,
            adapters: vec![AdapterSignatures {
                owner: "local:App".into(),
                key: "adder".into(),
                operations: vec![AdapterOperation {
                    key: "increment".into(),
                    signature: Some(CoreSignature {
                        parameters: vec![("value".into(), Type::Int)],
                        result: Type::Int,
                    }),
                }],
            }],
        }
    }

    #[test]
    fn adapter_calls_match_their_table_entry() {
        let program = verify(vec![calling(0, 0, Type::Int)]).unwrap();
        assert!(
            program.check_adapter_calls().is_err(),
            "a call needs a table"
        );
        let program = program.with_adapters(table()).unwrap();
        program.check_adapter_calls().unwrap();
        assert_eq!(
            program.adapters().unwrap().operation(0, 0).unwrap().key,
            "increment"
        );
    }

    #[test]
    fn a_program_table_records_the_signatures_of_called_operations() {
        let program = verify(vec![calling(0, 1, Type::Int)]).unwrap();
        let layout = AdapterLayout {
            owner: "local:App".into(),
            key: "adder".into(),
            operations: vec![
                ("decrement".into(), vec!["value".into()]),
                ("increment".into(), vec!["value".into()]),
            ],
        };
        let table = program
            .adapter_table("b".repeat(64), false, vec![layout.clone()])
            .unwrap();
        assert_eq!(table.adapters[0].operations[0].signature, None, "uncalled");
        assert_eq!(
            table.adapters[0].operations[1].signature,
            Some(CoreSignature {
                parameters: vec![("value".into(), Type::Int)],
                result: Type::Int
            })
        );
        let program = program.with_adapters(table).unwrap();
        program.check_adapter_calls().unwrap();
        let mut wrong = layout;
        wrong.operations[1].1.push("extra".into());
        let error = verify(vec![calling(0, 1, Type::Int)])
            .unwrap()
            .adapter_table("b".repeat(64), false, vec![wrong])
            .unwrap_err();
        assert_eq!(error.1.check, V::AdapterArgumentMismatch);
    }

    #[test]
    fn adapter_calls_refuse_other_indexes_types_and_malformed_tables() {
        let index = verify(vec![calling(1, 0, Type::Int)])
            .unwrap()
            .with_adapters(table())
            .unwrap_err();
        assert_eq!(index.1.check, V::AdapterIndexOutOfRange);
        let result = verify(vec![calling(0, 0, Type::String)])
            .unwrap()
            .with_adapters(table())
            .unwrap_err();
        assert_eq!(result.1.check, V::AdapterResultMismatch);
        let mut argument = table();
        argument.adapters[0].operations[0]
            .signature
            .as_mut()
            .unwrap()
            .parameters[0]
            .1 = Type::String;
        let error = verify(vec![calling(0, 0, Type::Int)])
            .unwrap()
            .with_adapters(argument)
            .unwrap_err();
        assert_eq!(error.1.check, V::AdapterArgumentMismatch);
        let mut digest = table();
        digest.digest = "not a digest".into();
        let error = verify(vec![calling(0, 0, Type::Int)])
            .unwrap()
            .with_adapters(digest)
            .unwrap_err();
        assert_eq!(error.1.check, V::AdapterTableInvalid);
    }
}
