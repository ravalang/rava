//! Checked private document carriers and shared pure markup operations.
use super::*;
use rava_format::{
    Value,
    markup::{self as m, html, markdown},
};
fn check_urls(nodes: &[html::Node], maximum: usize) -> m::Result<()> {
    for node in nodes {
        if let html::Node::Element {
            attributes,
            children,
            ..
        } = node
        {
            for attr in attributes {
                if let html::AttributeValue::Url(u) = &attr.value
                    && u.text.len() > maximum
                {
                    return Err(m::unsafe_url(
                        m::UrlProblem::Length,
                        None,
                        Some(maximum),
                        Some(u.text.len()),
                    ));
                }
            }
            check_urls(children, maximum)?;
        }
    }
    Ok(())
}
fn fault(e: m::Error) -> RuntimeError {
    match e.issue {
        m::Issue::Limit => match e.evidence {
            m::Evidence::Budget {
                resource,
                maximum: Some(maximum),
                observed,
            } => RuntimeError::budget(resource, maximum as u64, observed.map(|n| n as u64)),
            m::Evidence::Budget {
                resource, observed, ..
            } => RuntimeError::allocation(resource, observed.map(|n| n as u64)),
            _ => RuntimeError::Internal(
                crate::checks::Check::MarkupResourceFailureLacksBudgetEvidence,
            ),
        },
        _ => RuntimeError::InvalidKind,
    }
}
impl Runtime {
    fn markup_data(
        &mut self,
        value: u64,
        node: u32,
        depth: usize,
        count: &mut usize,
    ) -> Result<Value, RuntimeError> {
        self.tick()?;
        *count += 1;
        if depth > rava_format::MAX_DEPTH * 3 + 8 {
            return Err(RuntimeError::budget(
                "markup carrier nesting",
                (rava_format::MAX_DEPTH * 3 + 8) as u64,
                Some(depth as u64),
            ));
        }
        if *count > rava_format::MAX_NODES * 16 {
            return Err(RuntimeError::budget(
                "markup carrier nodes",
                (rava_format::MAX_NODES * 16) as u64,
                Some(*count as u64),
            ));
        }
        self.expect_role(node, 18)?;
        let case = self.variant(value, node)?.case;
        let kind = self.payload_kind(node, case)?;
        let payload = self.variant_payload(value, node, case, kind)?;
        match case {
            3 => {
                let len = self.get_string(payload)?.len();
                self.temporary(len, 16)?;
                Ok(Value::String(self.get_string(payload)?.to_owned()))
            }
            4 => {
                let values = self.list_values(payload, kind)?;
                self.temporary(values.len(), 256)?;
                let mut result = self.vector(values.len())?;
                for v in values {
                    result.push(self.markup_data(v, node, depth + 1, count)?);
                }
                Ok(Value::Array(result))
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    pub(super) fn markup_root(&mut self, value: u64, kind: u32) -> Result<Value, RuntimeError> {
        self.expect_role(kind, 33)?;
        if !matches!(
            self.display_type(kind, ""),
            "Html" | "Ui" | "Markdown" | "SafeUrl" | "MarkupAttribute"
        ) {
            return Err(RuntimeError::InvalidKind);
        }
        let root = self
            .record(value, kind)?
            .fields
            .first()
            .copied()
            .flatten()
            .ok_or(RuntimeError::InvalidKind)?;
        self.markup_data(root, self.field_kind(kind, 0)?, 0, &mut 0)
    }
    fn markup_build(&mut self, kind: u32, value: &Value) -> Result<u64, RuntimeError> {
        match self.display_type(kind, "") {
            "Html" | "Ui" => {
                html::from_data(value).map_err(fault)?;
            }
            "Markdown" => markdown::validate(value).map_err(fault)?,
            "SafeUrl" => {
                m::Url::from_data(value).map_err(fault)?;
            }
            "MarkupAttribute" => {
                html::read_attribute(value).map_err(fault)?;
            }
            _ => return Err(RuntimeError::InvalidKind),
        }
        let normalized = if self.display_type(kind, "") == "Markdown" {
            Some(markdown::normalize(value).map_err(fault)?)
        } else {
            None
        };
        let value = normalized.as_ref().unwrap_or(value);
        let root = self.import_json(value, self.field_kind(kind, 0)?)?;
        self.build_record(kind, &[root])
    }
    fn markup_outcome(&mut self, out: u32, value: m::Result<Value>) -> Result<u64, RuntimeError> {
        match value {
            Ok(v) => {
                let kind = self.payload_kind(out, 0)?;
                let value = self.markup_build(kind, &v)?;
                self.new_variant(out, 0, value, kind)
            }
            Err(e) => {
                let tag = match e.issue {
                    m::Issue::MalformedSyntax => 0,
                    m::Issue::UnsupportedContent => 1,
                    m::Issue::UnsafeUrl => 2,
                    m::Issue::Limit => return Err(fault(e)),
                };
                let kind = self.payload_kind(out, 1)?;
                let issue = self.new_variant(kind, tag, 0, NO_PAYLOAD)?;
                self.new_variant(out, 1, issue, kind)
            }
        }
    }
    fn markup_children(&mut self, value: u64, kind: u32) -> Result<Vec<html::Node>, RuntimeError> {
        let nodes = self.list_values(value, kind)?;
        let element = self.list_shape(kind)?.1;
        let mut children = vec![];
        for node in nodes {
            let data = self.markup_root(node, element)?;
            let mut more = html::from_data(&data).map_err(fault)?;
            if children.len().saturating_add(more.len()) > rava_format::MAX_NODES {
                return Err(RuntimeError::budget(
                    "markup nodes",
                    rava_format::MAX_NODES as u64,
                    children.len().checked_add(more.len()).map(|n| n as u64),
                ));
            }
            children.append(&mut more);
        }
        html::validate(&children, false).map_err(fault)?;
        Ok(children)
    }
    fn markup_handle(&self, value: u64, kind: u32) -> Result<u64, RuntimeError> {
        self.record(value, kind)?
            .fields
            .first()
            .copied()
            .flatten()
            .ok_or(RuntimeError::InvalidKind)
    }
    fn markup_array(&mut self, node: u32, values: &[u64]) -> Result<u64, RuntimeError> {
        let list = self.payload_kind(node, 4)?;
        let payload = self.build_list(list, values)?;
        self.new_variant(node, 4, payload, list)
    }
    fn markup_array_values(&mut self, root: u64, node: u32) -> Result<Vec<u64>, RuntimeError> {
        let list = self.payload_kind(node, 4)?;
        let value = self.variant_payload(root, node, 4, list)?;
        self.list_values(value, list)
    }
    fn markup_shared_children(
        &mut self,
        value: u64,
        kind: u32,
        node: u32,
    ) -> Result<u64, RuntimeError> {
        let element = self.list_shape(kind)?.1;
        let documents = self.list_values(value, kind)?;
        let mut children = vec![];
        for document in documents {
            let root = self.markup_handle(document, element)?;
            for child in self.markup_array_values(root, node)? {
                let fields = self.markup_array_values(child, node)?;
                let tag = self.variant_payload(fields[0], node, 3, 4)?;
                if self.get_string(tag)? == "text" {
                    let text = self.variant_payload(fields[1], node, 3, 4)?;
                    if self.get_string(text)?.is_empty() {
                        continue;
                    }
                    if let Some(previous) = children.last().copied() {
                        let fields = self.markup_array_values(previous, node)?;
                        let tag = self.variant_payload(fields[0], node, 3, 4)?;
                        if self.get_string(tag)? == "text" {
                            let prior = self.variant_payload(fields[1], node, 3, 4)?;
                            self.temporary(
                                self.get_string(prior)?.len() + self.get_string(text)?.len(),
                                2,
                            )?;
                            let joined =
                                format!("{}{}", self.get_string(prior)?, self.get_string(text)?);
                            let merged =
                                self.import_json(&m::a(vec![m::s("text"), m::s(joined)]), node)?;
                            *children.last_mut().unwrap() = merged;
                            continue;
                        }
                    }
                }
                self.temporary(1, 8)?;
                children.push(child);
            }
        }
        self.markup_array(node, &children)
    }
    pub(super) fn markup_operation(
        &mut self,
        op: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::resources::validate_operation(
            self,
            op,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|_| RuntimeError::InvalidKind)?;
        let (value, kind) = args[0];
        let authority = if matches!(op, 74 | 77 | 82) {
            let g = self.grant_value(args[1].0, args[1].1, rava_host::Kind::ApplicationUrls)?;
            let (prefix, maximum) = self.host.application_urls(g).map_err(RuntimeError::Host)?;
            Some((prefix.to_owned(), maximum))
        } else {
            None
        };
        let prefix = authority.as_ref().map(|a| a.0.as_str());
        let maximum = authority.as_ref().map_or(4096, |a| a.1);
        match op {
            73 | 74 | 95 => {
                let parsed = m::url(self.get_string(value)?, prefix, maximum).map(|u| u.data());
                if op == 95 {
                    self.markup_build(out, &parsed.map_err(fault)?)
                } else {
                    self.markup_outcome(out, parsed)
                }
            }
            75 => {
                let root = self.markup_root(value, kind)?;
                let url = m::Url::from_data(&root).map_err(fault)?;
                self.allocate_string(url.text)
            }
            76 | 77 | 79 => {
                let text = self.get_string(value)?;
                if text.len() > rava_format::MAX_INPUT {
                    return Err(RuntimeError::budget(
                        "markup input bytes",
                        rava_format::MAX_INPUT as u64,
                        Some(text.len() as u64),
                    ));
                }
                let length = text.len();
                self.temporary(length.saturating_mul(24).saturating_add(1024), 1)?;
                let parsed = if op == 79 {
                    markdown::parse(self.get_string(value)?)
                } else {
                    html::parse_with_limit(self.get_string(value)?, false, false, prefix, maximum)
                        .and_then(|n| {
                            check_urls(&n, maximum)?;
                            html::data(&n)
                        })
                };
                self.markup_outcome(out, parsed)
            }
            78 | 80 | 87 => {
                let root = self.markup_root(value, kind)?;
                let rendered = if op == 80 {
                    markdown::render(&root)
                } else {
                    html::from_data(&root).and_then(|n| html::render(&n))
                }
                .map_err(fault)?;
                self.temporary(rendered.len(), 1)?;
                self.allocate_string(rendered)
            }
            81 | 82 => {
                let root = self.markup_root(value, kind)?;
                let converted =
                    markdown::to_html_with_limit(&root, prefix, maximum).and_then(|n| {
                        check_urls(&n, maximum)?;
                        html::data(&n)
                    });
                self.markup_outcome(out, converted)
            }
            83 | 88 => {
                self.temporary(self.get_string(value)?.len(), 16)?;
                let text = self.get_string(value)?.to_owned();
                let data = html::data(&[html::Node::Text(text)]).map_err(fault)?;
                self.markup_build(out, &data)
            }
            84 | 90 => {
                let children = self.markup_children(value, kind)?;
                html::validate(&children, false).map_err(fault)?;
                let root = self.markup_shared_children(value, kind, self.field_kind(out, 0)?)?;
                self.build_record(out, &[root])
            }
            85 | 86 => {
                let root = self.markup_root(value, kind)?;
                html::from_data(&root).map_err(fault)?;
                self.build_record(out, &[self.markup_handle(value, kind)?])
            }
            89 => {
                self.temporary(self.get_string(value)?.len(), 16)?;
                let name = self.get_string(value)?.to_owned();
                let attributes = self.list_values(args[1].0, args[1].1)?;
                let attr_kind = self.list_shape(args[1].1)?.1;
                let mut attrs = vec![];
                for attr in attributes {
                    let root = self.markup_root(attr, attr_kind)?;
                    attrs.push(html::read_attribute(&root).map_err(fault)?);
                }
                let children = self.markup_children(args[2].0, args[2].1)?;
                let nodes = vec![html::Node::Element {
                    name,
                    attributes: attrs,
                    children,
                    range: 0..0,
                    closing: None,
                }];
                html::validate(&nodes, false).map_err(fault)?;
                let node = self.field_kind(out, 0)?;
                let tag = self.import_json(&m::s("element"), node)?;
                let name = self.new_variant(node, 3, value, 4)?;
                let mut attrs = vec![];
                for attr in self.list_values(args[1].0, args[1].1)? {
                    attrs.push(self.markup_handle(attr, attr_kind)?);
                }
                let attrs = self.markup_array(node, &attrs)?;
                let children = self.markup_shared_children(args[2].0, args[2].1, node)?;
                let element = self.markup_array(node, &[tag, name, attrs, children])?;
                let root = self.markup_array(node, &[element])?;
                self.build_record(out, &[root])
            }
            91 | 92 => {
                self.temporary(self.get_string(value)?.len(), 16)?;
                let name = self.get_string(value)?.to_owned();
                let value = if op == 91 {
                    {
                        self.temporary(self.get_string(args[1].0)?.len(), 16)?;
                        html::AttributeValue::Text(self.get_string(args[1].0)?.to_owned())
                    }
                } else {
                    let data = self.markup_root(args[1].0, args[1].1)?;
                    html::AttributeValue::Url(m::Url::from_data(&data).map_err(fault)?)
                };
                let data = html::attribute_data(&html::Attribute {
                    name,
                    value,
                    range: 0..0,
                })
                .map_err(fault)?;
                self.markup_build(out, &data)
            }
            93 => {
                let values = self.list_values(value, kind)?;
                let element = self.list_shape(kind)?.1;
                let mut events = vec![];
                for value in values {
                    events.push(self.markup_data(value, element, 0, &mut 0)?);
                }
                self.markup_build(out, &Value::Array(events))
            }
            94 => {
                let root = self.markup_root(value, kind)?;
                markdown::validate(&root).map_err(fault)?;
                let node = self.field_kind(kind, 0)?;
                let root = self
                    .record(value, kind)?
                    .fields
                    .first()
                    .copied()
                    .flatten()
                    .ok_or(RuntimeError::InvalidKind)?;
                self.variant_payload(root, node, 4, out)
            }
            470 => {
                let documents = self.list_values(value, kind)?;
                let element = self.list_shape(kind)?.1;
                let node = self.field_kind(out, 0)?;
                let mut events = Vec::new();
                let mut shared = Vec::new();
                for document in documents {
                    let root = self.markup_root(document, element)?;
                    markdown::validate(&root).map_err(fault)?;
                    let Value::Array(mut more) = root else {
                        return Err(RuntimeError::InvalidKind);
                    };
                    self.temporary(more.len(), std::mem::size_of::<Value>() + 8)?;
                    events
                        .try_reserve(more.len())
                        .map_err(|_| RuntimeError::allocation("Markdown join events", None))?;
                    events.append(&mut more);
                    let root = self.markup_handle(document, element)?;
                    let children = self.markup_array_values(root, node)?;
                    shared
                        .try_reserve(children.len())
                        .map_err(|_| RuntimeError::allocation("Markdown join nodes", None))?;
                    shared.extend(children);
                }
                markdown::validate(&Value::Array(events)).map_err(fault)?;
                let root = self.markup_array(node, &shared)?;
                self.build_record(out, &[root])
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}
