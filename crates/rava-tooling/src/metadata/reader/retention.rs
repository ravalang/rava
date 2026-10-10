//! Admission for the reader's temporary identity and graph indexes.
use super::*;
use crate::metadata::retention::Memory;
use std::mem::size_of;
pub(super) fn reserve(memory: &mut Memory, bytes: usize) -> Result<()> {
    memory.reserve(bytes).map_err(|_| ReadError::Limit)
}
pub(super) fn projected(memory: &mut Memory, value: &impl serde::Serialize) -> Result<()> {
    let bytes = memory.projection(value).map_err(|_| ReadError::Limit)?;
    reserve(memory, bytes)
}
pub(super) fn entry<K, V>(memory: &mut Memory, count: usize) -> Result<()> {
    memory
        .map_entry::<K, V>(count)
        .map_err(|_| ReadError::Limit)
}
pub(super) fn encoded(value: &Value, memory: &mut Memory) -> Result<Vec<u8>> {
    let length = admission::encoded_len(value, MAX_EXPORT_BYTES).map_err(|_| ReadError::Limit)?;
    let mut prepared = rava_source::canonical::Prepared::new(value, length, memory.remaining())
        .map_err(|_| ReadError::Limit)?;
    let scratch = prepared.metadata_bytes();
    let output = length.max(8).saturating_mul(3);
    reserve(memory, output.saturating_add(scratch))?;
    let bytes = prepared.encode().map_err(|_| ReadError::Limit)?;
    drop(prepared);
    // The workspace has dropped; the returned output remains admitted.
    memory.release(scratch + output.saturating_sub(bytes.capacity()));
    if bytes.capacity() > output {
        reserve(memory, bytes.capacity() - output)?;
    }
    Ok(bytes)
}
pub(super) fn key(
    identity: &identity::Context,
    value: &Value,
    memory: &mut Memory,
) -> Result<SymbolKey> {
    projected(memory, value)?;
    let bytes = encoded(value, memory)?;
    let decoded = identity
        .wire()?
        .decode_key(&bytes, memory.remaining())
        .map_err(identity::failure);
    let encoded_bytes = bytes.capacity();
    drop(bytes);
    memory.release(encoded_bytes);
    decoded
}
pub(super) fn module(
    identity: &identity::Context,
    value: &Value,
    memory: &mut Memory,
) -> Result<ModuleIdentity> {
    projected(memory, value)?;
    let bytes = encoded(value, memory)?;
    let decoded = identity
        .wire()?
        .decode_module(&bytes, memory.remaining())
        .map_err(identity::failure);
    let encoded_bytes = bytes.capacity();
    drop(bytes);
    memory.release(encoded_bytes);
    decoded
}
pub(super) fn vectors(memory: &mut Memory, types: usize) -> Result<()> {
    reserve(
        memory,
        types.saturating_mul(size_of::<u8>() + size_of::<usize>()),
    )
}

/// The visitor owns only temporary locals and borrows retained indexes. Its
/// locals drop before either unit result releases their complete admission.
pub(super) fn temporary(
    memory: &mut Memory,
    visit: impl FnOnce(&mut Memory) -> Result<()>,
) -> Result<()> {
    let before = memory.used();
    let result = visit(memory);
    memory.release(memory.used() - before);
    result
}

pub(super) fn release_encoded(bytes: Vec<u8>, memory: &mut Memory) {
    let retained = bytes.capacity();
    drop(bytes);
    memory.release(retained);
}

pub(super) fn copied<T: rava_compiler::metadata::TypedMetadata>(
    value: &T,
    memory: &mut Memory,
) -> Result<T> {
    memory.copy(value).map_err(|_| ReadError::Limit)
}
