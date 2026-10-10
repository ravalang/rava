use super::*;
use crate::{
    Block, BlockId, Comparison, Instruction, Operation, Parameter, Register, RegisterInfo,
    Terminator,
};

pub(super) struct Builder {
    pub function: Function,
    current: BlockId,
}
impl Builder {
    pub fn new(parameters: &[Type], result_type: Type, span: Span) -> Result<Self> {
        if parameters.len() > crate::MAX_PARAMETERS {
            return Err(TemplateError::Budget {
                resource: "comparison helper parameters",
                maximum: crate::MAX_PARAMETERS,
                observed: parameters.len(),
            });
        }
        let mut this = Self {
            function: Function {
                name: "$comparison".into(),
                span,
                parameters: vec![],
                result_type,
                effects: 0,
                registers: vec![],
                blocks: vec![],
            },
            current: BlockId(0),
        };
        this.block(&[])?;
        for (index, ty) in parameters.iter().enumerate() {
            let register = this.register(*ty)?;
            this.function.parameters.push(Parameter {
                label: format!("argument{index}"),
                register,
                ty: *ty,
                span,
            });
        }
        this.emit(Type::Unit, Operation::BeginSemanticWork)?;
        Ok(this)
    }
    pub fn span(&self) -> Span {
        self.function.span
    }
    pub fn arg(&self, index: usize) -> Register {
        self.function.parameters[index].register
    }
    pub fn ty(&self, register: Register) -> Type {
        self.function.registers[register.0].ty
    }
    pub fn register(&mut self, ty: Type) -> Result<Register> {
        if self.function.registers.len() >= crate::MAX_REGISTERS {
            return Err(TemplateError::Budget {
                resource: "comparison helper registers",
                maximum: crate::MAX_REGISTERS,
                observed: self.function.registers.len().saturating_add(1),
            });
        }
        let register = Register(self.function.registers.len());
        self.function.registers.push(RegisterInfo {
            ty,
            span: self.span(),
            name: None,
        });
        Ok(register)
    }
    pub fn block(&mut self, parameters: &[Type]) -> Result<(BlockId, Vec<Register>)> {
        if self.function.blocks.len() >= crate::MAX_BLOCKS {
            return Err(TemplateError::Budget {
                resource: "comparison helper blocks",
                maximum: crate::MAX_BLOCKS,
                observed: self.function.blocks.len().saturating_add(1),
            });
        }
        let registers = parameters
            .iter()
            .map(|ty| self.register(*ty))
            .collect::<Result<Vec<_>>>()?;
        let id = BlockId(self.function.blocks.len());
        self.function.blocks.push(Block {
            parameters: registers.clone(),
            instructions: vec![],
            terminator: Terminator::Trap,
        });
        Ok((id, registers))
    }
    pub fn enter(&mut self, block: BlockId) {
        self.current = block;
    }
    pub fn end(&mut self, terminator: Terminator) {
        self.function.blocks[self.current.0].terminator = terminator;
    }
    pub fn jump(&mut self, target: BlockId, arguments: Vec<Register>) {
        self.end(Terminator::Jump { target, arguments });
    }
    pub fn branch(&mut self, condition: Register, yes: BlockId, no: BlockId) {
        self.end(Terminator::Branch { condition, yes, no });
    }
    pub fn emit(&mut self, ty: Type, operation: Operation) -> Result<Register> {
        let destination = self.register(ty)?;
        let span = self.span();
        self.function.blocks[self.current.0]
            .instructions
            .push(Instruction {
                destination,
                operation,
                span,
            });
        Ok(destination)
    }
    pub fn tick(&mut self) -> Result<()> {
        self.emit(Type::Unit, Operation::SemanticWorkTick)
            .map(|_| ())
    }
    pub fn done(&mut self, value: Register) -> Result<()> {
        self.emit(Type::Unit, Operation::EndSemanticWork)?;
        self.end(Terminator::Return(value));
        Ok(())
    }
    pub fn boolean(&mut self, value: bool) -> Result<Register> {
        self.emit(Type::Bool, Operation::Bool(value))
    }
    pub fn integer(&mut self, value: i64) -> Result<Register> {
        let positive = self.emit(
            Type::Int,
            Operation::Integer {
                radix: 10,
                digits: value.unsigned_abs().to_string(),
            },
        )?;
        if value < 0 {
            self.emit(Type::Int, Operation::Negate(positive))
        } else {
            Ok(positive)
        }
    }
    pub fn compare(
        &mut self,
        operator: Comparison,
        left: Register,
        right: Register,
    ) -> Result<Register> {
        self.emit(Type::Bool, Operation::Compare(operator, left, right))
    }
    pub fn call(
        &mut self,
        function: FunctionId,
        arguments: Vec<Register>,
        result: Type,
    ) -> Result<Register> {
        self.emit(
            result,
            Operation::Call {
                function,
                arguments,
            },
        )
    }
    pub fn field(
        &mut self,
        context: &Context<'_>,
        value: Register,
        field: usize,
    ) -> Result<Register> {
        let Type::Record(record) = self.ty(value) else {
            return Err(TemplateError::Shape);
        };
        let ty = context.field(Type::Record(record), field)?;
        self.emit(
            ty,
            Operation::ProjectField {
                value,
                record,
                field,
            },
        )
    }
    pub fn payload(
        &mut self,
        context: &Context<'_>,
        value: Register,
        case: usize,
    ) -> Result<Register> {
        let Type::Variant(variant) = self.ty(value) else {
            return Err(TemplateError::Shape);
        };
        let ty = context.payload(Type::Variant(variant), case)?;
        self.emit(
            ty,
            Operation::VariantPayload {
                value,
                variant,
                case,
            },
        )
    }
    pub fn record(&mut self, ty: Type, fields: Vec<Register>) -> Result<Register> {
        let Type::Record(record) = ty else {
            return Err(TemplateError::Shape);
        };
        self.emit(ty, Operation::ConstructRecord { record, fields })
    }
    pub fn case(&mut self, ty: Type, case: usize, payload: Option<Register>) -> Result<Register> {
        let Type::Variant(variant) = ty else {
            return Err(TemplateError::Shape);
        };
        self.emit(
            ty,
            Operation::ConstructVariant {
                variant,
                case,
                payload,
            },
        )
    }
    pub fn is_case(&mut self, value: Register, case: usize) -> Result<Register> {
        let Type::Variant(variant) = self.ty(value) else {
            return Err(TemplateError::Shape);
        };
        self.emit(
            Type::Bool,
            Operation::IsCase {
                value,
                variant,
                case,
            },
        )
    }
    pub fn cons(&mut self, layout: ListLayout, head: Register, tail: Register) -> Result<Register> {
        let link = self.record(Type::Record(layout.link), vec![head, tail])?;
        self.case(layout.ty, 1, Some(link))
    }
    pub fn uncons(
        &mut self,
        context: &Context<'_>,
        list: Register,
    ) -> Result<(Register, Register)> {
        let link = self.payload(context, list, 1)?;
        Ok((self.field(context, link, 0)?, self.field(context, link, 1)?))
    }
    pub fn state(&mut self, context: &Context<'_>, values: &[Register]) -> Result<Register> {
        let (last, rest) = values.split_last().ok_or(TemplateError::Shape)?;
        let mut value = *last;
        for head in rest.iter().rev() {
            let ty = context.carrier(&CarrierShape::pair(
                CarrierShape::Existing(self.ty(*head)),
                CarrierShape::Existing(self.ty(value)),
            ))?;
            value = self.record(ty, vec![*head, value])?;
        }
        Ok(value)
    }
    pub fn unstate(
        &mut self,
        context: &Context<'_>,
        mut state: Register,
        count: usize,
    ) -> Result<Vec<Register>> {
        let mut values = Vec::with_capacity(count);
        for _ in 1..count {
            values.push(self.field(context, state, 0)?);
            state = self.field(context, state, 1)?;
        }
        values.push(state);
        Ok(values)
    }
    pub fn begin_scope(&mut self) -> Result<()> {
        self.emit(Type::Unit, Operation::BeginScope).map(|_| ())
    }
    pub fn renew(&mut self, state: Register) -> Result<Register> {
        self.emit(self.ty(state), Operation::RenewScope(state))
    }
    pub fn end_scope(&mut self, result: Register) -> Result<Register> {
        self.emit(self.ty(result), Operation::EndScope(result))
    }
    pub fn finish(self) -> Result<Function> {
        if self
            .function
            .blocks
            .iter()
            .any(|b| matches!(b.terminator, Terminator::Trap))
        {
            return Err(TemplateError::Body);
        }
        Ok(self.function)
    }
}
