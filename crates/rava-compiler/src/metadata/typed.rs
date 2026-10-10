//! Typed clone owners share a heap receipt independently of JSON projection.
use rava_source::{
    Diagnostic,
    identity::{InlineParameter, InlineType, ModuleIdentity, SymbolKey},
};
use serde::Serialize;
use std::mem::size_of;

const DEPTH: usize = 128;
const FRAMES: usize = DEPTH + 1;
type Reserve<'a> = &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>;
type Failure<'a> = &'a dyn Fn() -> Diagnostic;
// One recursive clone level can retain these partial owners and child cursors
// while a nested clone is built. Their backing belongs to the heap credit;
// these inline controls remain beside their eventual containing destinations.
type CloneOwners = (
    InlineType,
    SymbolKey,
    ModuleIdentity,
    Vec<InlineType>,
    Vec<InlineParameter>,
    Vec<String>,
    String,
    Box<InlineType>,
);
type ChildCursors = (
    std::slice::Iter<'static, InlineType>,
    std::slice::Iter<'static, InlineParameter>,
    std::slice::Iter<'static, String>,
    usize,
);
type GuardCompound =
    serde_json::ser::Compound<'static, std::io::Sink, serde_json::ser::CompactFormatter>;

mod sealed {
    use super::*;
    pub trait Sealed {
        fn heap(&self, maximum: usize, requested: bool) -> Result<usize, usize>;
        fn copy_reserved(&self, copy: &mut Copy<'_>) -> Result<Self, Diagnostic>
        where
            Self: Sized;
    }
}

/// Closed inventory of compiler metadata values that own typed heap storage.
/// The implementations preserve the existing identity and wire contracts.
pub trait TypedMetadata: Clone + Serialize + sealed::Sealed {}
impl TypedMetadata for ModuleIdentity {}
impl TypedMetadata for SymbolKey {}
impl TypedMetadata for InlineType {}

/// Temporary borrowed frame and copy controls, excluding the resulting heap.
pub fn typed_metadata_workspace_bytes() -> usize {
    // The borrowed guard retains one compound/cursor level per admitted JSON
    // depth, plus its four counters, writer/formatter references and serializer.
    // Compound contains a serializer reference and State, independently of W/F.
    let guard =
        FRAMES * (size_of::<GuardCompound>() + size_of::<ChildCursors>()) + size_of::<[usize; 8]>();
    let clone = FRAMES * (size_of::<CloneOwners>() + size_of::<ChildCursors>());
    size_of::<Heap<'static>>() + size_of::<Copy<'static>>() + guard + clone
}

fn guard(value: &impl Serialize) -> Result<(), ()> {
    // Preserve the existing depth and encoded-size guards independently of
    // hypothetical JSON object storage in the caller's remaining allowance.
    super::projected_json_storage(value, usize::MAX)
        .map(|_| ())
        .map_err(|_| ())
}

/// Measure actual nested capacities; the containing owner retains the root header.
/// The caller admits `typed_metadata_workspace_bytes()` for this borrowed walk.
pub fn typed_metadata_heap_storage<T: TypedMetadata>(
    value: &T,
    maximum: usize,
) -> Result<usize, usize> {
    guard(value).map_err(|_| maximum.saturating_add(1))?;
    value.heap(maximum, false)
}

/// Copy the closed typed inventory under the caller's complete live ledger.
/// Requested backing is admitted before allocation and actual capacity surplus
/// before writing or attaching children. Failed staging releases its new owners.
pub fn copy_typed_metadata<T: TypedMetadata>(
    value: &T,
    reserve: Reserve<'_>,
    release: &mut dyn FnMut(usize),
    failure: Failure<'_>,
) -> Result<T, Diagnostic> {
    let workspace = typed_metadata_workspace_bytes();
    reserve(workspace)?;
    let result = (|| {
        guard(value).map_err(|_| failure())?;
        let requested = value.heap(usize::MAX, true).map_err(|_| failure())?;
        reserve(requested)?;
        let (result, surplus) = {
            let mut copy = Copy {
                reserve,
                failure,
                credit: requested,
                surplus: 0,
            };
            let result = value.copy_reserved(&mut copy);
            debug_assert!(result.is_err() || copy.credit == 0);
            (result, copy.surplus)
        };
        if result.is_err() {
            // The staged value has already unwound and dropped its heap.
            release(requested + surplus);
        }
        result
    })();
    release(workspace);
    result
}

#[derive(Clone, Copy)]
enum Frame<'a> {
    Type(&'a InlineType, usize),
    Arguments(&'a [InlineType], usize),
    Parameters(&'a [InlineParameter], usize),
}
struct Heap<'a> {
    frames: [Option<Frame<'a>>; FRAMES],
    length: usize,
    used: usize,
    maximum: usize,
    requested: bool,
}
impl<'a> Heap<'a> {
    fn new(maximum: usize, requested: bool) -> Self {
        Self {
            frames: [None; FRAMES],
            length: 0,
            used: 0,
            maximum,
            requested,
        }
    }
    fn add(&mut self, bytes: usize) -> Result<(), usize> {
        self.used = self.used.checked_add(bytes).ok_or(usize::MAX)?;
        if self.used > self.maximum {
            Err(self.used)
        } else {
            Ok(())
        }
    }
    fn vector<T>(&mut self, value: &Vec<T>) -> Result<(), usize> {
        let count = if self.requested {
            value.len()
        } else {
            value.capacity()
        };
        self.add(count.checked_mul(size_of::<T>()).ok_or(usize::MAX)?)
    }
    fn text(&mut self, value: &String) -> Result<(), usize> {
        self.add(if self.requested {
            value.len()
        } else {
            value.capacity()
        })
    }
    fn module(&mut self, value: &ModuleIdentity) -> Result<(), usize> {
        match value {
            ModuleIdentity::Standalone { domain } => {
                if let Some(domain) = domain {
                    self.text(domain)?;
                }
            }
            ModuleIdentity::Project { domain } => self.text(domain)?,
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                self.text(instance)?;
                self.text(domain)?;
            }
            ModuleIdentity::Core { catalog_digest } => self.text(catalog_digest)?,
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => {
                self.text(bundle_digest)?;
                self.text(domain)?;
            }
        }
        Ok(())
    }
    fn key(&mut self, value: &SymbolKey) -> Result<(), usize> {
        self.module(&value.module)?;
        self.vector(&value.name)?;
        for part in &value.name {
            self.text(part)?;
        }
        Ok(())
    }
    fn push(&mut self, frame: Frame<'a>) -> Result<(), usize> {
        let slot = self
            .frames
            .get_mut(self.length)
            .ok_or(self.maximum.saturating_add(1))?;
        *slot = Some(frame);
        self.length += 1;
        Ok(())
    }
    fn form(&mut self, value: &'a InlineType) -> Result<(), usize> {
        self.push(Frame::Type(value, 0))?;
        while self.length != 0 {
            self.length -= 1;
            match self.frames[self.length].take().expect("admitted frame") {
                Frame::Arguments(values, depth) => {
                    if let Some((first, rest)) = values.split_first() {
                        if !rest.is_empty() {
                            self.push(Frame::Arguments(rest, depth))?;
                        }
                        self.push(Frame::Type(first, depth))?;
                    }
                }
                Frame::Parameters(values, depth) => {
                    if let Some((first, rest)) = values.split_first() {
                        self.text(&first.label)?;
                        if !rest.is_empty() {
                            self.push(Frame::Parameters(rest, depth))?;
                        }
                        self.push(Frame::Type(&first.ty, depth))?;
                    }
                }
                Frame::Type(value, depth) => {
                    if depth > DEPTH {
                        return Err(self.maximum.saturating_add(1));
                    }
                    match value {
                        InlineType::Named {
                            declaration,
                            arguments,
                            ..
                        } => {
                            self.key(declaration)?;
                            self.vector(arguments)?;
                            self.push(Frame::Arguments(arguments, depth + 1))?;
                        }
                        InlineType::Parameter { owner, .. } => self.key(owner)?,
                        InlineType::Function {
                            parameters,
                            result,
                            effects,
                        } => {
                            self.vector(parameters)?;
                            self.add(size_of::<InlineType>())?;
                            self.vector(effects)?;
                            for effect in effects {
                                self.text(effect)?;
                            }
                            self.push(Frame::Type(result, depth + 1))?;
                            self.push(Frame::Parameters(parameters, depth + 1))?;
                        }
                        InlineType::Validated {
                            value,
                            rule,
                            fingerprint,
                        } => {
                            self.add(size_of::<InlineType>())?;
                            self.key(rule)?;
                            self.text(fingerprint)?;
                            self.push(Frame::Type(value, depth + 1))?;
                        }
                        InlineType::Opaque { .. } => {}
                    }
                }
            }
        }
        Ok(())
    }
}

pub struct Copy<'a> {
    reserve: Reserve<'a>,
    failure: Failure<'a>,
    credit: usize,
    surplus: usize,
}
impl Copy<'_> {
    fn consume(&mut self, bytes: usize) {
        self.credit = self
            .credit
            .checked_sub(bytes)
            .expect("complete typed clone preadmission");
    }
    fn surplus(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        (self.reserve)(bytes)?;
        self.surplus += bytes;
        Ok(())
    }
    fn text(&mut self, value: &str) -> Result<String, Diagnostic> {
        self.consume(value.len());
        let mut result = String::new();
        result
            .try_reserve_exact(value.len())
            .map_err(|_| (self.failure)())?;
        self.surplus(result.capacity().saturating_sub(value.len()))?;
        result.push_str(value);
        Ok(result)
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        self.consume(count * size_of::<T>());
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| (self.failure)())?;
        self.surplus((result.capacity() - count) * size_of::<T>())?;
        Ok(result)
    }
    fn strings(&mut self, values: &[String]) -> Result<Vec<String>, Diagnostic> {
        let mut result = self.vector(values.len())?;
        for value in values {
            result.push(self.text(value)?);
        }
        Ok(result)
    }
    fn module(&mut self, value: &ModuleIdentity) -> Result<ModuleIdentity, Diagnostic> {
        Ok(match value {
            ModuleIdentity::Standalone { domain } => ModuleIdentity::Standalone {
                domain: domain
                    .as_deref()
                    .map(|value| self.text(value))
                    .transpose()?,
            },
            ModuleIdentity::Project { domain } => ModuleIdentity::Project {
                domain: self.text(domain)?,
            },
            ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
                instance: self.text(instance)?,
                domain: self.text(domain)?,
            },
            ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
                instance: self.text(instance)?,
                domain: self.text(domain)?,
            },
            ModuleIdentity::Core { catalog_digest } => ModuleIdentity::Core {
                catalog_digest: self.text(catalog_digest)?,
            },
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => ModuleIdentity::Standard {
                bundle_digest: self.text(bundle_digest)?,
                domain: self.text(domain)?,
            },
        })
    }
    fn key(&mut self, value: &SymbolKey) -> Result<SymbolKey, Diagnostic> {
        Ok(SymbolKey {
            module: self.module(&value.module)?,
            kind: value.kind,
            name: self.strings(&value.name)?,
        })
    }
    fn boxed(&mut self, value: &InlineType) -> Result<Box<InlineType>, Diagnostic> {
        let result = self.form(value)?;
        self.consume(size_of::<InlineType>());
        Ok(Box::new(result))
    }
    fn form(&mut self, value: &InlineType) -> Result<InlineType, Diagnostic> {
        Ok(match value {
            InlineType::Named {
                declaration,
                arguments,
                opaque,
            } => {
                let declaration = self.key(declaration)?;
                let mut result = self.vector(arguments.len())?;
                for argument in arguments {
                    result.push(self.form(argument)?);
                }
                InlineType::Named {
                    declaration,
                    arguments: result,
                    opaque: *opaque,
                }
            }
            InlineType::Parameter { owner, ordinal } => InlineType::Parameter {
                owner: self.key(owner)?,
                ordinal: *ordinal,
            },
            InlineType::Function {
                parameters,
                result,
                effects,
            } => {
                let mut copied = self.vector(parameters.len())?;
                for parameter in parameters {
                    copied.push(InlineParameter {
                        label: self.text(&parameter.label)?,
                        ty: self.form(&parameter.ty)?,
                    });
                }
                InlineType::Function {
                    parameters: copied,
                    result: self.boxed(result)?,
                    effects: self.strings(effects)?,
                }
            }
            InlineType::Validated {
                value,
                rule,
                fingerprint,
            } => InlineType::Validated {
                value: self.boxed(value)?,
                rule: self.key(rule)?,
                fingerprint: self.text(fingerprint)?,
            },
            InlineType::Opaque { token } => InlineType::Opaque { token: *token },
        })
    }
}

impl sealed::Sealed for ModuleIdentity {
    fn heap(&self, maximum: usize, requested: bool) -> Result<usize, usize> {
        let mut heap = Heap::new(maximum, requested);
        heap.module(self)?;
        Ok(heap.used)
    }
    fn copy_reserved(&self, copy: &mut Copy<'_>) -> Result<Self, Diagnostic> {
        copy.module(self)
    }
}
impl sealed::Sealed for SymbolKey {
    fn heap(&self, maximum: usize, requested: bool) -> Result<usize, usize> {
        let mut heap = Heap::new(maximum, requested);
        heap.key(self)?;
        Ok(heap.used)
    }
    fn copy_reserved(&self, copy: &mut Copy<'_>) -> Result<Self, Diagnostic> {
        copy.key(self)
    }
}
impl sealed::Sealed for InlineType {
    fn heap(&self, maximum: usize, requested: bool) -> Result<usize, usize> {
        let mut heap = Heap::new(maximum, requested);
        heap.form(self)?;
        Ok(heap.used)
    }
    fn copy_reserved(&self, copy: &mut Copy<'_>) -> Result<Self, Diagnostic> {
        copy.form(self)
    }
}

#[cfg(test)]
mod tests;
