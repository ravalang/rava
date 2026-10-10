//! Borrowed shape checks shared by transport validation and original restoration.
use super::*;

pub(crate) fn array(value: &Value) -> Result<&[Value], WireError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or(WireError::Malformed)
}
pub(crate) fn boolean(value: &Value) -> Result<bool, WireError> {
    value.as_bool().ok_or(WireError::Malformed)
}
pub(crate) fn number(value: &Value) -> Result<u64, WireError> {
    value.as_u64().ok_or(WireError::Malformed)
}
pub(crate) fn index(value: &Value) -> Result<usize, WireError> {
    number(value)?.try_into().map_err(|_| WireError::Malformed)
}
fn u32_number(value: &Value) -> Result<u32, WireError> {
    number(value)?.try_into().map_err(|_| WireError::Malformed)
}
pub(crate) fn optional_text(value: &Value) -> Result<Option<&str>, WireError> {
    if value.is_null() {
        Ok(None)
    } else {
        value.as_str().map(Some).ok_or(WireError::Malformed)
    }
}
fn optional_number(value: &Value) -> Result<Option<u64>, WireError> {
    if value.is_null() {
        Ok(None)
    } else {
        number(value).map(Some)
    }
}
pub(crate) fn pair(value: &Value) -> Result<(usize, usize), WireError> {
    let values = array(value)?;
    if values.len() != 2 {
        return Err(WireError::Malformed);
    }
    Ok((index(&values[0])?, index(&values[1])?))
}
pub(crate) fn location(value: &Value, label: bool) -> Result<(), WireError> {
    let object = value.as_object().ok_or(WireError::Malformed)?;
    const BASE: [&str; 11] = [
        "source",
        "file_id",
        "revision",
        "start",
        "end",
        "line",
        "column",
        "utf16_column",
        "end_line",
        "end_column",
        "end_utf16_column",
    ];
    let native = object.contains_key("source_hash");
    let with_label = label || object.contains_key("primary") || object.contains_key("message");
    let expected = BASE.len() + usize::from(native) + 2 * usize::from(with_label);
    if object.len() != expected || BASE.iter().any(|key| !object.contains_key(*key)) {
        return Err(WireError::Invalid("location fields"));
    }
    optional_text(&value["source"])?;
    let file = number(&value["file_id"])?;
    number(&value["revision"])?;
    let start = number(&value["start"])?;
    let end = number(&value["end"])?;
    if file == 0 || start > end {
        return Err(WireError::Invalid("source byte range"));
    }
    let mut positions = [None; 6];
    for (index, key) in BASE[5..].iter().enumerate() {
        positions[index] = optional_number(&value[*key])?;
        if positions[index] == Some(0) {
            return Err(WireError::Invalid("source position"));
        }
    }
    if positions.iter().any(Option::is_some) && positions.iter().any(Option::is_none) {
        return Err(WireError::Invalid("partial source positions"));
    }
    if positions[3] < positions[0]
        || (positions[3] == positions[0]
            && (positions[4] < positions[1] || positions[5] < positions[2]))
    {
        return Err(WireError::Invalid("source position order"));
    }
    if native && !rava_source::identity::valid_digest(text(value, "source_hash")?) {
        return Err(WireError::Invalid("source hash"));
    }
    if with_label {
        boolean(value.get("primary").ok_or(WireError::Malformed)?)?;
        text(value, "message")?;
    }
    Ok(())
}
#[derive(Clone, Copy)]
pub(crate) enum Revisions {
    Local,
    Portable,
}
pub(crate) fn proposals(
    values: &Value,
    facts: usize,
    revisions: Revisions,
) -> Result<(), WireError> {
    for p in array(values)? {
        fields(
            p,
            &[
                "kind",
                "message",
                "preview",
                "preview_changes",
                "assumption",
                "evidence",
                "edits",
                "validation",
            ],
        )?;
        let kind = text(p, "kind")?;
        if !matches!(kind, "hint" | "example" | "template") {
            return Err(WireError::Malformed);
        }
        text(p, "message")?;
        let preview = text(p, "preview")?;
        let assumption = optional_text(&p["assumption"])?;
        if kind == "example" && assumption.is_none_or(str::is_empty) {
            return Err(WireError::Invalid("example assumption"));
        }
        for r in array(&p["preview_changes"])? {
            let (start, end) = pair(r)?;
            if start > end
                || end > preview.len()
                || !preview.is_char_boundary(start)
                || !preview.is_char_boundary(end)
            {
                return Err(WireError::Invalid("preview range"));
            }
        }
        for reference in array(&p["evidence"])? {
            if index(reference)? >= facts {
                return Err(WireError::Invalid("proposal evidence"));
            }
        }
        for edit in array(&p["edits"])? {
            fields(edit, &["location", "replacement"])?;
            location(&edit["location"], false)?;
            text(edit, "replacement")?;
        }
        if !p["validation"].is_null() {
            let v = &p["validation"];
            fields(v, &["scope", "result", "source_revisions"])?;
            if !matches!(text(v, "scope")?, "constraint" | "enclosing_body")
                || !matches!(text(v, "result")?, "checked" | "incomplete")
            {
                return Err(WireError::Malformed);
            }
            for revision in array(&v["source_revisions"])? {
                match revisions {
                    Revisions::Local => {
                        fields(revision, &["file_id", "revision"])?;
                        let file = number(&revision["file_id"])?;
                        number(&revision["revision"])?;
                        if file == 0 {
                            return Err(WireError::Invalid("revision file identity"));
                        }
                    }
                    Revisions::Portable => {
                        fields(revision, &["source", "source_hash"])?;
                        text(revision, "source")?;
                        text(revision, "source_hash")?;
                    }
                }
            }
        }
    }
    Ok(())
}
pub(crate) fn explanation(value: &Value) -> Result<Reason, WireError> {
    fields(
        value,
        &[
            "schema_version",
            "source_presentation",
            "reason",
            "family",
            "facts",
            "causes",
            "assistance_truncated",
            "assistance_work",
            "proposals",
        ],
    )?;
    if u32_number(&value["schema_version"])? != ANALYSIS_SCHEMA_VERSION {
        return Err(WireError::Invalid("diagnostic schema version"));
    }
    if !matches!(
        text(value, "source_presentation")?,
        "excerpt" | "location_only"
    ) {
        return Err(WireError::Malformed);
    }
    let name = text(value, "reason")?;
    let reason = Reason::ALL
        .iter()
        .copied()
        .find(|reason| reason.id() == name)
        .ok_or(WireError::Invalid("diagnostic reason"))?;
    if text(value, "family")? != reason.family().name() {
        return Err(WireError::Invalid("diagnostic family"));
    }
    boolean(&value["assistance_truncated"])?;
    index(&value["assistance_work"])?;
    if array(&value["facts"])?.len() > MAX_FACTS || array(&value["causes"])?.len() > MAX_EDGES {
        return Err(WireError::Limit);
    }
    Ok(reason)
}
pub(crate) fn knowledge(value: &Value) -> Result<Knowledge, WireError> {
    match text(value, "knowledge")? {
        "established" => Ok(Knowledge::Established),
        "incomplete" => Ok(Knowledge::Incomplete),
        "conflicting" => Ok(Knowledge::Conflicting),
        _ => Err(WireError::Malformed),
    }
}
pub(crate) fn fact(value: &Value) -> Result<(), WireError> {
    fields(value, &["value", "clipped_fields", "origin", "knowledge"])?;
    if !value["origin"].is_null() {
        location(&value["origin"], false)?;
    }
    for path in array(&value["clipped_fields"])? {
        path.as_str().ok_or(WireError::Malformed)?;
    }
    knowledge(value)?;
    Ok(())
}
pub(crate) fn retained_facts(
    decoded: &Explanation,
    presentation_bytes: usize,
) -> Result<(), WireError> {
    let mut omission_order = None;
    let bounded = matches!(
        decoded.reason,
        Reason::LibraryFailure
            | Reason::TestAssertionFalse
            | Reason::TestRuleViolation
            | Reason::TestConcerns
    );
    let mut bytes = presentation_bytes;
    if bounded && bytes > MAX_FIELD_BYTES {
        return Err(WireError::Limit);
    }
    for (index, retained) in decoded.facts.iter().enumerate() {
        if let FactValue::EvidenceOmitted { cause, .. } = &retained.value {
            let order = match cause {
                OmissionCause::Protected => 0,
                OmissionCause::Unavailable => 1,
                OmissionCause::Limit => 2,
            };
            if omission_order.is_some_and(|previous| previous >= order)
                || (omission_order.is_none() && index > 61)
            {
                return Err(WireError::Invalid("omission ordering"));
            }
            omission_order = Some(order);
        } else if omission_order.is_some() {
            return Err(WireError::Invalid("fact after omission"));
        }
        if bounded {
            let retained_bytes = match &retained.value {
                FactValue::EvidenceOmitted { cause, amount } => {
                    cause.name().len() + amount.as_ref().map_or(0, Natural::decimal_bytes)
                }
                _ => {
                    retained_fact_bytes(retained, MAX_FIELD_BYTES).map_err(|_| WireError::Limit)?
                }
            };
            bytes = bytes
                .checked_add(retained_bytes)
                .filter(|n| *n <= MAX_FIELD_BYTES)
                .ok_or(WireError::Limit)?;
        }
    }
    Ok(())
}
/// Call after the shared semantic validator has established valid acyclic edges.
pub(crate) fn cause_depth(decoded: &Explanation) -> Result<(), WireError> {
    fn depth(node: usize, edges: &[(usize, usize)], cache: &mut [usize; MAX_FACTS]) -> usize {
        if cache[node] != 0 {
            return cache[node];
        }
        cache[node] = 1 + edges
            .iter()
            .filter(|&&(from, _)| from == node)
            .map(|&(_, to)| depth(to, edges, cache))
            .max()
            .unwrap_or(0);
        cache[node]
    }
    let mut cache = [0; MAX_FACTS];
    if (0..decoded.facts.len()).any(|i| depth(i, &decoded.causes, &mut cache) > MAX_DEPTH) {
        return Err(WireError::Limit);
    }
    Ok(())
}
/// Validate outer presentation fields and return their retained free-text count.
pub(crate) fn diagnostic(value: &Value) -> Result<usize, WireError> {
    let native = value.get("native_site").is_some();
    let keys = [
        "code",
        "rule",
        "severity",
        "message",
        "presentation_clipping",
        "source",
        "labels",
        "notes",
        "explanation",
        "native_site",
    ];
    fields(value, &keys[..if native { 10 } else { 9 }])?;
    if text(value, "code")?.is_empty() {
        return Err(WireError::Invalid("diagnostic code"));
    }
    optional_text(&value["rule"])?;
    optional_text(&value["source"])?;
    if !matches!(text(value, "severity")?, "error" | "warning") {
        return Err(WireError::Malformed);
    }
    let message = text(value, "message")?;
    let notes = array(&value["notes"])?;
    for note in notes {
        note.as_str().ok_or(WireError::Malformed)?;
    }
    let clipping = &value["presentation_clipping"];
    fields(clipping, &["message", "notes"])?;
    boolean(&clipping["message"])?;
    let flags = array(&clipping["notes"])?;
    for flag in flags {
        boolean(flag)?;
    }
    if flags.len() != notes.len() {
        return Err(WireError::Invalid("presentation clipping length"));
    }
    for label in array(&value["labels"])? {
        location(label, true)?;
    }
    let mut bytes = message.len();
    if !value["explanation"].is_null() {
        let bounded = matches!(
            value["explanation"]["reason"].as_str().unwrap_or_default(),
            "library.failure" | "test.assertion_false" | "test.rule_violation" | "test.concerns"
        );
        if bounded
            && (message.chars().nth(MAX_TEXT_SCALARS).is_some()
                || notes.iter().any(|n| {
                    n.as_str()
                        .expect("checked note")
                        .chars()
                        .nth(MAX_TEXT_SCALARS)
                        .is_some()
                }))
        {
            return Err(WireError::Limit);
        }
        for note in notes {
            bytes = bytes
                .checked_add(note.as_str().expect("checked note").len())
                .and_then(|n| n.checked_add(5))
                .ok_or(WireError::Limit)?;
        }
    }
    if native {
        let site = &value["native_site"];
        fields(site, &["version", "id", "operation"])?;
        if u32_number(&site["version"])? != 1 || u32_number(&site["id"])? == 0 {
            return Err(WireError::Invalid("native diagnostic site"));
        }
        text(site, "operation")?;
    }
    Ok(bytes)
}
