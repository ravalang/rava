use super::*;
use rava_source::Span;

pub(super) struct Builder {
    pub function: Function,
    pub current: usize,
    pub args: Vec<Register>,
}
impl Builder {
    pub fn new(prototype: &Function) -> Self {
        let mut function = Function {
            name: prototype.name.clone(),
            span: prototype.span,
            parameters: vec![],
            result_type: prototype.result_type,
            effects: prototype.effects,
            registers: vec![],
            blocks: vec![],
        };
        let mut args = vec![];
        for parameter in &prototype.parameters {
            let register = Register(function.registers.len());
            function.registers.push(RegisterInfo {
                ty: parameter.ty,
                span: parameter.span,
                name: None,
            });
            function.parameters.push(Parameter {
                register,
                ..parameter.clone()
            });
            args.push(register);
        }
        function.blocks.push(Block {
            parameters: vec![],
            instructions: vec![],
            terminator: Terminator::Trap,
        });
        Self {
            function,
            current: 0,
            args,
        }
    }
    pub fn span(&self) -> Span {
        self.function.span
    }
    pub fn emit(&mut self, ty: Type, operation: Operation) -> Register {
        let destination = Register(self.function.registers.len());
        self.function.registers.push(RegisterInfo {
            ty,
            span: self.span(),
            name: None,
        });
        let span = self.span();
        self.function.blocks[self.current]
            .instructions
            .push(Instruction {
                destination,
                operation,
                span,
            });
        destination
    }
    pub fn integer(&mut self, value: i32) -> Register {
        self.emit(
            Type::Int,
            Operation::Integer {
                radix: 10,
                digits: value.to_string(),
            },
        )
    }
    pub fn text(&mut self, value: impl Into<String>) -> Register {
        self.emit(Type::String, Operation::String(value.into()))
    }
    pub fn block(&mut self) -> BlockId {
        let id = BlockId(self.function.blocks.len());
        self.function.blocks.push(Block {
            parameters: vec![],
            instructions: vec![],
            terminator: Terminator::Trap,
        });
        id
    }
    pub fn branch(&mut self, condition: Register, yes: BlockId, no: BlockId) {
        self.function.blocks[self.current].terminator = Terminator::Branch { condition, yes, no };
    }
    pub fn ret(&mut self, value: Register) {
        self.function.blocks[self.current].terminator = Terminator::Return(value);
    }
    pub fn record(
        &mut self,
        ty: Type,
        fields: Vec<Register>,
    ) -> Result<Register, VerificationError> {
        let Type::Record(record) = ty else {
            return Err(bad());
        };
        Ok(self.emit(ty, Operation::ConstructRecord { record, fields }))
    }
    pub fn construct(
        &mut self,
        ty: Type,
        case: usize,
        payload: Option<Register>,
    ) -> Result<Register, VerificationError> {
        let Type::Variant(variant) = ty else {
            return Err(bad());
        };
        Ok(self.emit(
            ty,
            Operation::ConstructVariant {
                variant,
                case,
                payload,
            },
        ))
    }
    pub fn project(
        &mut self,
        context: &Context<'_>,
        ty: Type,
        value: Register,
        field: usize,
    ) -> Result<Register, VerificationError> {
        let Type::Record(record) = ty else {
            return Err(bad());
        };
        Ok(self.emit(
            context.field(ty, field)?,
            Operation::ProjectField {
                value,
                record,
                field,
            },
        ))
    }
    pub fn is_case(
        &mut self,
        ty: Type,
        value: Register,
        case: usize,
    ) -> Result<Register, VerificationError> {
        let Type::Variant(variant) = ty else {
            return Err(bad());
        };
        Ok(self.emit(
            Type::Bool,
            Operation::IsCase {
                value,
                variant,
                case,
            },
        ))
    }
    pub fn payload(
        &mut self,
        context: &Context<'_>,
        ty: Type,
        value: Register,
        case: usize,
    ) -> Result<Register, VerificationError> {
        let Type::Variant(variant) = ty else {
            return Err(bad());
        };
        Ok(self.emit(
            context.payload(ty, case)?,
            Operation::VariantPayload {
                value,
                variant,
                case,
            },
        ))
    }
}
