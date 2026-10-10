//! Scalar-prefix projection of the explicitly selected rule explanation.
use super::{Runtime, RuntimeError};
use rava_source::evidence::MAX_TEXT_SCALARS;

pub(super) struct Prefix {
    pub text: String,
    pub clipped: bool,
    maximum: usize,
    scalars: usize,
    nodes: usize,
    paragraphs: usize,
}
impl Prefix {
    fn node(&mut self, runtime: &mut Runtime, depth: usize) -> Result<bool, RuntimeError> {
        runtime.tick()?;
        self.nodes += 1;
        if depth > 128 || self.nodes > 16_384 {
            self.clipped = true;
        }
        Ok(!self.clipped)
    }
    fn scalar(&mut self, runtime: &mut Runtime, scalar: char) -> Result<(), RuntimeError> {
        runtime.tick()?;
        let next = self.text.len().saturating_add(scalar.len_utf8());
        if self.scalars == MAX_TEXT_SCALARS || next > self.maximum {
            self.clipped = true;
            return Ok(());
        }
        if next > self.text.capacity() {
            let capacity = self
                .text
                .capacity()
                .saturating_mul(2)
                .max(32)
                .min(self.maximum);
            self.text
                .try_reserve_exact(capacity - self.text.len())
                .map_err(|_| {
                    RuntimeError::allocation("diagnostic explanation bytes", Some(capacity as u64))
                })?;
        }
        self.text.push(scalar);
        self.scalars += 1;
        Ok(())
    }
    fn literal(&mut self, runtime: &mut Runtime, value: u64) -> Result<(), RuntimeError> {
        let mut byte = 0;
        loop {
            let scalar = runtime.get_string(value)?[byte..].chars().next();
            let Some(scalar) = scalar else {
                return Ok(());
            };
            self.scalar(runtime, scalar)?;
            if self.clipped {
                return Ok(());
            }
            byte += scalar.len_utf8();
        }
    }
    fn link(
        &mut self,
        runtime: &mut Runtime,
        value: u64,
        kind: u32,
        depth: usize,
    ) -> Result<Option<(u64, u32, u64, u32)>, RuntimeError> {
        if !self.node(runtime, depth)? {
            return Ok(None);
        }
        let (link, element) = runtime.list_shape(kind)?;
        let node = runtime.variant(value, kind)?;
        if node.case == 0 {
            return Ok(None);
        }
        if node.case != 1 {
            return Err(RuntimeError::InvalidKind);
        }
        let pair = node.payload.ok_or(RuntimeError::InvalidKind)?;
        Ok(Some((pair, link, runtime.rf(pair, link, 0)?, element)))
    }
    fn document(
        &mut self,
        runtime: &mut Runtime,
        value: u64,
        kind: u32,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        if !self.node(runtime, depth)? {
            return Ok(());
        }
        if runtime.role(kind) != 16 {
            return Err(RuntimeError::InvalidKind);
        }
        let list = runtime.field_kind(kind, 0)?;
        let mut cursor = runtime.rf(value, kind, 0)?;
        while let Some((pair, link, block, block_kind)) =
            self.link(runtime, cursor, list, depth + 1)?
        {
            if !self.node(runtime, depth + 1)? {
                break;
            }
            let node = runtime.variant(block, block_kind)?;
            let case = node.case;
            let payload = node.payload.ok_or(RuntimeError::InvalidKind)?;
            let payload_kind = runtime.payload_kind(block_kind, case)?;
            match case {
                0 => {
                    if self.paragraphs > 0 {
                        self.scalar(runtime, '\n')?;
                        if self.clipped {
                            break;
                        }
                        self.scalar(runtime, '\n')?;
                        if self.clipped {
                            break;
                        }
                    }
                    self.paragraphs += 1;
                    self.inlines(runtime, payload, payload_kind, depth + 2)?;
                }
                1 => self.document(runtime, payload, payload_kind, depth + 2)?,
                _ => return Err(RuntimeError::InvalidKind),
            }
            if self.clipped {
                break;
            }
            cursor = runtime.rf(pair, link, 1)?;
        }
        Ok(())
    }
    fn inlines(
        &mut self,
        runtime: &mut Runtime,
        mut cursor: u64,
        list: u32,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        while let Some((pair, link, inline, kind)) = self.link(runtime, cursor, list, depth)? {
            if !self.node(runtime, depth)? {
                break;
            }
            let node = runtime.variant(inline, kind)?;
            let (case, payload) = (node.case, node.payload);
            match case {
                0 => self.literal(runtime, payload.ok_or(RuntimeError::InvalidKind)?)?,
                1 => {
                    let span = payload.ok_or(RuntimeError::InvalidKind)?;
                    let span_kind = runtime.payload_kind(kind, 1)?;
                    let nested_list = runtime.field_kind(span_kind, 0)?;
                    let nested = runtime.rf(span, span_kind, 0)?;
                    self.inlines(runtime, nested, nested_list, depth + 1)?;
                }
                2 => self.scalar(runtime, '\n')?,
                _ => return Err(RuntimeError::InvalidKind),
            }
            if self.clipped {
                break;
            }
            cursor = runtime.rf(pair, link, 1)?;
        }
        Ok(())
    }
}

pub(super) fn explanation(
    runtime: &mut Runtime,
    value: u64,
    kind: u32,
    maximum: usize,
) -> Result<Prefix, RuntimeError> {
    let mut prefix = Prefix {
        text: String::new(),
        clipped: false,
        maximum: maximum.min(MAX_TEXT_SCALARS * 4),
        scalars: 0,
        nodes: 0,
        paragraphs: 0,
    };
    prefix.document(runtime, value, kind, 0)?;
    Ok(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn prefix(maximum: usize) -> Prefix {
        Prefix {
            text: String::new(),
            clipped: false,
            maximum,
            scalars: 0,
            nodes: 0,
            paragraphs: 0,
        }
    }
    #[test]
    fn selected_text_retains_the_exact_scalar_prefix_and_clipping_boundary() {
        for (count, clipped) in [(4096, false), (4097, true)] {
            let mut runtime = Runtime::default();
            runtime.enter().unwrap();
            let original = "😀".repeat(count);
            let value = runtime.allocate_string(original.clone()).unwrap();
            let mut output = prefix(32_768);
            output.literal(&mut runtime, value).unwrap();
            assert_eq!(output.text, "😀".repeat(4096));
            assert_eq!(output.clipped, clipped);
            assert_eq!(runtime.get_string(value).unwrap(), original);
        }
        let mut runtime = Runtime::default();
        runtime.enter().unwrap();
        let value = runtime.allocate_string("e😀x".into()).unwrap();
        let mut output = prefix(4);
        output.literal(&mut runtime, value).unwrap();
        assert_eq!(output.text, "e");
        assert!(output.clipped);
    }
    #[test]
    fn selected_text_work_refusal_preserves_the_retained_input() {
        let mut runtime = Runtime::default();
        runtime.enter().unwrap();
        let value = runtime
            .allocate_string("retained explanation".into())
            .unwrap();
        let charged = runtime.charged_bytes();
        runtime.limits.steps = Some(runtime.steps + 3);
        assert!(prefix(32_768).literal(&mut runtime, value).is_err());
        assert_eq!(runtime.get_string(value).unwrap(), "retained explanation");
        assert_eq!(runtime.charged_bytes(), charged);
    }
}
