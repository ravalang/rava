//! Finished JSON owners retain capacities after projection scratch has dropped.
use super::Memory;
use serde_json::Value;
use std::mem::size_of;

const DEPTH: usize = 128;
const FRAMES: usize = DEPTH + 1;

enum Frame<'a> {
    Value(&'a Value, usize),
    Array(std::slice::Iter<'a, Value>, usize),
    Object(serde_json::map::Iter<'a>, usize),
}
struct Heap<'a> {
    frames: [Option<Frame<'a>>; FRAMES],
    length: usize,
    bytes: usize,
    maximum: usize,
}

/// Both finished JSON and typed child visits share this one admitted workspace.
pub(in crate::metadata) fn workspace_bytes() -> usize {
    size_of::<Heap<'static>>() + rava_compiler::metadata::typed_metadata_workspace_bytes()
}

/// The containing owner retains the root Value header. Object child headers
/// belong to their B-tree nodes and array child headers to their Vec backing.
/// The caller keeps workspace_bytes admitted throughout this borrowed walk.
pub(in crate::metadata) fn json_heap_storage(
    value: &Value,
    maximum: usize,
) -> Result<usize, usize> {
    rava_compiler::metadata::projected_json_storage(value, usize::MAX)
        .map_err(|_| maximum.saturating_add(1))?;
    let mut heap = Heap {
        frames: [const { None }; FRAMES],
        length: 0,
        bytes: 0,
        maximum,
    };
    heap.push(Frame::Value(value, 0))?;
    while heap.length != 0 {
        heap.length -= 1;
        match heap.frames[heap.length]
            .take()
            .expect("admitted JSON frame")
        {
            Frame::Array(mut values, depth) => {
                if let Some(value) = values.next() {
                    heap.push(Frame::Array(values, depth))?;
                    heap.push(Frame::Value(value, depth))?;
                }
            }
            Frame::Object(mut values, depth) => {
                if let Some((key, value)) = values.next() {
                    heap.add(key.capacity())?;
                    heap.push(Frame::Object(values, depth))?;
                    heap.push(Frame::Value(value, depth))?;
                }
            }
            Frame::Value(value, depth) => {
                if depth > DEPTH {
                    return Err(maximum.saturating_add(1));
                }
                match value {
                    Value::String(text) => heap.add(text.capacity())?,
                    Value::Array(values) => {
                        heap.add(
                            values
                                .capacity()
                                .checked_mul(size_of::<Value>())
                                .ok_or(usize::MAX)?,
                        )?;
                        heap.push(Frame::Array(values.iter(), depth + 1))?;
                    }
                    Value::Object(values) => {
                        // An empty B-tree can retain a leaf after removing its
                        // last key. Include that possible root allocation too.
                        heap.add(Memory::map_storage::<String, Value>(values.len().max(1)))?;
                        heap.push(Frame::Object(values.iter(), depth + 1))?;
                    }
                    Value::Null | Value::Bool(_) | Value::Number(_) => {}
                }
            }
        }
    }
    Ok(heap.bytes)
}
impl<'a> Heap<'a> {
    fn add(&mut self, bytes: usize) -> Result<(), usize> {
        self.bytes = self.bytes.checked_add(bytes).ok_or(usize::MAX)?;
        if self.bytes > self.maximum {
            Err(self.bytes)
        } else {
            Ok(())
        }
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
}

#[cfg(test)]
mod tests;
