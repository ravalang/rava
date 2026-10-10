//! Dynamic tree schema validation while native type tables are being assembled.
use super::*;
impl Runtime {
    fn raw_field(&self, kind: u32, index: usize) -> Result<u32, RuntimeError> {
        self.schemas[self.schema_index(kind)?]
            .fields
            .get(index)
            .and_then(|f| f.kind)
            .ok_or(RuntimeError::InvalidKind)
    }
    fn raw_payload(&self, kind: u32, index: usize) -> Result<u32, RuntimeError> {
        self.variant_schemas[self.variant_schema_index(kind)?]
            .cases
            .get(index)
            .and_then(|f| f.payload_kind)
            .filter(|k| *k != NO_PAYLOAD)
            .ok_or(RuntimeError::InvalidKind)
    }
    fn raw_list(&self, kind: u32) -> Result<u32, RuntimeError> {
        self.expect_role(kind, 4)?;
        self.raw_field(self.raw_payload(kind, 1)?, 0)
    }
    pub(super) fn validate_tree_role(&self, kind: u32, role: u8) -> Result<(), RuntimeError> {
        if [18, 22, 29, 30, 31, 32].contains(&role) {
            let cases = &self.variant_schemas[self.variant_schema_index(kind)?].cases;
            let names: &[&str] = match role {
                18 => &[
                    "NullNode",
                    "BoolNode",
                    "NumberNode",
                    "StringNode",
                    "ListNode",
                    "ObjectNode",
                ],
                22 => &["Wildcard", "Field", "Indexed"],
                29 => &["Invalid"],
                30 => &["Missing", "Ambiguous"],
                31 => &["Mismatch"],
                32 => &[
                    "NonTerminatingNumber",
                    "MalformedSyntax",
                    "DuplicateKey",
                    "UnsupportedValue",
                ],
                _ => unreachable!(),
            };
            if cases.iter().map(|c| c.name.as_str()).collect::<Vec<_>>() != names {
                return Err(RuntimeError::InvalidKind);
            }
            if [18, 22, 30, 32].contains(&role) && cases[0].payload_kind != Some(NO_PAYLOAD) {
                return Err(RuntimeError::InvalidKind);
            }
            if role == 32 && cases.iter().any(|c| c.payload_kind != Some(NO_PAYLOAD)) {
                return Err(RuntimeError::InvalidKind);
            }
            match role {
                18 => {
                    if self.raw_payload(kind, 1)? != 1 || self.raw_payload(kind, 3)? != 4 {
                        return Err(RuntimeError::InvalidKind);
                    }
                    self.expect_role(self.raw_payload(kind, 2)?, 20)?;
                    if self.raw_list(self.raw_payload(kind, 4)?)? != kind {
                        return Err(RuntimeError::InvalidKind);
                    }
                    let dictionary = self.raw_payload(kind, 5)?;
                    self.expect_role(dictionary, 10)?;
                    let pair = self.raw_list(self.raw_field(dictionary, 0)?)?;
                    self.expect_role(pair, 3)?;
                    if self.raw_field(pair, 0)? != 4 || self.raw_field(pair, 1)? != kind {
                        return Err(RuntimeError::InvalidKind);
                    }
                }
                22 => {
                    if self.raw_payload(kind, 1)? != 4 {
                        return Err(RuntimeError::InvalidKind);
                    }
                    let pair = self.raw_payload(kind, 2)?;
                    self.expect_role(pair, 3)?;
                    if self.raw_field(pair, 0)? != 4 {
                        return Err(RuntimeError::InvalidKind);
                    }
                    self.expect_role(self.raw_field(pair, 1)?, 6)?;
                }
                29 => self.expect_role(self.raw_payload(kind, 0)?, 23)?,
                30 => self.expect_role(self.raw_payload(kind, 1)?, 24)?,
                31 => self.expect_role(self.raw_payload(kind, 0)?, 28)?,
                _ => {}
            }
        } else {
            let fields = &self.schemas[self.schema_index(kind)?].fields;
            let names: &[&str] = match role {
                19 | 36 => &["root"],
                20 => &["value"],
                21 => &["steps"],
                23 => &["offset", "explanation"],
                24 => &["count", "locations"],
                25 => &["decode"],
                26 => &["name", "version", "check"],
                27 => &["value", "schema_name", "schema_version"],
                28 => &["location", "expected", "actual"],
                _ => return Err(RuntimeError::InvalidKind),
            };
            if fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>() != names {
                return Err(RuntimeError::InvalidKind);
            }
            match role {
                19 | 36 => self.expect_role(self.raw_field(kind, 0)?, 18)?,
                20 => {
                    if self.raw_field(kind, 0)? != 3 {
                        return Err(RuntimeError::InvalidKind);
                    }
                }
                21 => self.expect_role(self.raw_list(self.raw_field(kind, 0)?)?, 22)?,
                23 => {
                    self.expect_role(self.raw_field(kind, 0)?, 6)?;
                    self.expect_role(self.raw_field(kind, 1)?, 16)?;
                }
                24 => {
                    self.expect_role(self.raw_field(kind, 0)?, 6)?;
                    if self.raw_list(self.raw_field(kind, 1)?)? != 4 {
                        return Err(RuntimeError::InvalidKind);
                    }
                }
                25 => self.expect_role(self.raw_field(kind, 0)?, 5)?,
                26 => {
                    if self.raw_field(kind, 0)? != 4 || self.raw_field(kind, 1)? != 4 {
                        return Err(RuntimeError::InvalidKind);
                    }
                    self.expect_role(self.raw_field(kind, 2)?, 5)?;
                }
                27 => {
                    self.expect_role(self.raw_field(kind, 0)?, 19)?;
                    if self.raw_field(kind, 1)? != 4 || self.raw_field(kind, 2)? != 4 {
                        return Err(RuntimeError::InvalidKind);
                    }
                }
                28 if fields.iter().any(|f| f.kind != Some(4)) => {
                    return Err(RuntimeError::InvalidKind);
                }
                _ => {}
            }
        }
        Ok(())
    }
}
