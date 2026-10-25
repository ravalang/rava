use rava_source::{SourceLimit, SourceStore};

#[test]
fn existing_declarations_have_ordinary_representation_and_no_associations() {
    let mut sources = SourceStore::default();
    let source = sources
        .add(
            "ordinary.rava",
            b"public type Account has\n  private of Int\n  and supports of String\ntype Choice is either\n  First\n  or Second with Account\ndef closed(private of Int) ret Int =\n  return private\n",
            SourceLimit { max_bytes: 4096 },
        )
        .unwrap();
    let module = rava_syntax::parse(&source).unwrap();
    assert!(module.comparisons.is_empty());
    assert!(module.records[0].closed_span.is_none());
    assert!(
        module.records[0]
            .fields
            .iter()
            .all(|field| field.private_span.is_none())
    );
    assert!(module.variants[0].closed_span.is_none());
    assert_eq!(module.records[0].fields[0].name, "private");
    assert_eq!(module.records[0].fields[1].name, "supports");
    assert_eq!(module.functions[0].name, "closed");
}

fn source(text: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("concepts.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}

#[test]
fn placements_keep_exact_original_targets_keys_modifiers_and_source_order() {
    use rava_syntax::{ComparisonCapability as Capability, ComparisonPlacement as Placement};
    let text = "# Café\r\npublic closed type Day has\r\n  ordinal of Int\r\n  supports order using function day key\r\nDay supports equality using function `day with key`\r\nfor Day\r\n  supports order using function day key\r\n  supports equality using function day key\r\nclosed type Choice is either\r\n  First\r\n  or Second with Day\r\n  supports equality using function choice key\r\ndef day key(from day of Day) ret Int =\r\n  return day's ordinal\r\n";
    let snapshot = source(text);
    let module = rava_syntax::parse(&snapshot).unwrap();
    assert!(module.public.contains("type:Day"));
    let record = &module.records[0];
    assert_eq!(&text[record.closed_span.unwrap().range()], "closed");
    assert_eq!(&text[record.name_span.range()], "Day");
    assert_eq!(module.comparisons.len(), 5);
    let inline = &module.comparisons[0];
    assert!(matches!(inline.placement, Placement::Inline));
    assert_eq!(inline.target_span, record.name_span);
    assert_eq!(inline.capability, Capability::Order);
    assert_eq!(&text[inline.capability_span.range()], "order");
    assert_eq!(&text[inline.key_span.range()], "day key");
    assert_eq!(
        &text[inline.clause_span.range()],
        "supports order using function day key"
    );
    assert_eq!(inline.span, inline.clause_span);
    let standalone = &module.comparisons[1];
    assert!(matches!(standalone.placement, Placement::Standalone));
    assert_eq!(standalone.key, "day with key");
    assert_eq!(&text[standalone.key_span.range()], "`day with key`");
    assert_eq!(
        &text[standalone.span.range()],
        "Day supports equality using function `day with key`"
    );
    for clause in &module.comparisons[2..4] {
        let Placement::Grouped {
            header_span,
            block_span,
        } = clause.placement
        else {
            panic!()
        };
        assert_eq!(&text[header_span.range()], "for Day");
        assert!(block_span.range().start < clause.span.range().start);
        assert!(block_span.range().end >= clause.span.range().end);
        assert_eq!(&text[clause.target_span.range()], "Day");
    }
    assert_eq!(module.comparisons[4].target, "Choice");
    assert_eq!(
        &text[module.variants[0].closed_span.unwrap().range()],
        "closed"
    );
}

#[test]
fn contextual_member_names_and_private_modifiers_remain_distinct() {
    let text = "type Account has\n  private of Int\n  and private private of Int\n  and supports of String\n  and public of Int\n  and private score of Number\nclosed type Hidden has\n  private of Int\n  and supports of String\n  and public of Int\ndef closed(private of Int, supports of Int, equality of Int, order of Int, using amount of Int) ret Int =\n  return private\ndef function() ret Int =\n  return 1\n";
    let module = rava_syntax::parse(&source(text)).unwrap();
    let fields = &module.records[0].fields;
    assert!(fields[0].private_span.is_none());
    assert_eq!(fields[0].name, fields[1].name);
    assert_eq!(&text[fields[1].private_span.unwrap().range()], "private");
    assert_ne!(fields[1].private_span.unwrap(), fields[1].span);
    assert_eq!(fields[4].name, "score");
    assert!(fields[4].private_span.is_some());
    assert!(
        module.records[1]
            .fields
            .iter()
            .all(|f| f.private_span.is_none())
    );
    assert_eq!(module.functions[1].name, "function");
}

#[test]
fn generic_recursive_types_and_forward_external_clauses_parse() {
    let text = "for Box\n  supports order using function box key\nBox supports equality using function `box with key`\npublic closed type Box with any T has\n  value of T\n  and next of Option of Box of (T)\nclosed type Tree with any T is either\n  Leaf with T\n  or Branch with List of Tree of (T)\n  supports equality using function tree key\n";
    let module = rava_syntax::parse(&source(text)).unwrap();
    assert_eq!(module.records[0].generics.len(), 1);
    assert_eq!(module.variants[0].generics.len(), 1);
    assert_eq!(module.comparisons.len(), 3);
    assert_eq!(module.comparisons[0].target, "Box");
}

#[test]
fn malformed_modifiers_targets_keys_and_clause_order_are_rejected() {
    for text in [
        "closed public type Day has\n  ordinal of Int\n",
        "closed type Day has\n  private ordinal of Int\n",
        "closed type Day has\n  public ordinal of Int\n",
        "type Day has\n  public ordinal of Int\n",
        "type Day has\n  ordinal of Int\n  supports order using function day key\n",
        "type Choice is either\n  First\n  supports order using function choice key\n",
        "closed type Choice is either\n  private First\n",
        "closed type Day has\n  supports order using function day key\n",
        "closed type Day has\n  ordinal of Int\n  supports order using function day key\n  later of Int\n",
        "closed type Choice is either\n  First\n  supports order using function choice key\n  or Second\n",
        "for Day\n",
        "for Day\n  let key be 1\n",
        "public for Day\n  supports order using function day key\n",
        "public Day supports order using function day key\n",
        "A.Day supports order using function day key\n",
        "Day of Int supports order using function day key\n",
        "for Day of Int\n  supports order using function day key\n",
        "for A.Day\n  supports order using function day key\n",
        "Day supports order using function Keys.day key\n",
        "Day supports order using function day key()\n",
        "Day supports order using function function(value of Day) ret Int =\n  return 1\n",
        "Day supports order using function day with key\n",
        "Day supports hash using function day key\n",
    ] {
        assert!(
            rava_syntax::parse(&source(text)).is_err(),
            "accepted {text:?}"
        );
    }
}

#[test]
fn unfinished_clauses_anchor_insertions_after_the_last_token() {
    for tail in [
        "supports",
        "supports order",
        "supports order using",
        "supports order using function",
    ] {
        let text = format!("# Café\r\nDay {tail}\r\ndef next() ret Int =\r\n  return 1\r\n");
        let snapshot = source(&text);
        let parsed = rava_syntax::parse_recovering(&snapshot);
        let at = parsed.diagnostics[0]
            .labels
            .iter()
            .find(|label| label.primary)
            .unwrap()
            .span;
        let expected = text.find("\r\ndef next").unwrap();
        assert_eq!(at.range(), expected..expected, "{tail}");
        assert_eq!(snapshot.position(at.range().start).unwrap().line, 2);
        assert_eq!(parsed.module.functions[0].name, "next");
    }
}

#[test]
fn recovery_retains_following_new_declaration_forms() {
    let text = "Day supports order using\nclosed type Good has\n  value of Int\nGood supports order using function good key\nfor Good\n  supports equality using function good key\ndef good key(from good of Good) ret Int =\n  return good.value\n";
    let parsed = rava_syntax::parse_recovering(&source(text));
    assert_eq!(parsed.diagnostics.len(), 1);
    assert_eq!(parsed.module.records.len(), 1);
    assert_eq!(parsed.module.comparisons.len(), 2);
    assert_eq!(parsed.module.functions.len(), 1);
}

#[test]
fn clauses_do_not_consume_a_member_slot() {
    let fields = (0..128)
        .map(|n| format!("  {}field{n} of Int\n", if n == 0 { "" } else { "and " }))
        .collect::<String>();
    let text =
        format!("closed type Many has\n{fields}  supports equality using function many key\n");
    let parsed = rava_syntax::parse(&source(&text)).unwrap();
    assert_eq!(parsed.records[0].fields.len(), 128);
    assert_eq!(parsed.comparisons.len(), 1);
    let extra = format!("closed type Many has\n{fields}  and extra of Int\n");
    assert_eq!(
        rava_syntax::parse(&source(&extra)).unwrap_err()[0].code,
        "E_LIMIT"
    );
    let cases = (0..128)
        .map(|n| format!("  {}Case{n}\n", if n == 0 { "" } else { "or " }))
        .collect::<String>();
    let text =
        format!("closed type Many is either\n{cases}  supports equality using function many key\n");
    let parsed = rava_syntax::parse(&source(&text)).unwrap();
    assert_eq!(parsed.variants[0].cases.len(), 128);
    assert_eq!(parsed.comparisons.len(), 1);
    let extra = format!("closed type Many is either\n{cases}  or Extra\n");
    assert_eq!(
        rava_syntax::parse(&source(&extra)).unwrap_err()[0].code,
        "E_LIMIT"
    );
}

#[test]
fn source_concept_acceptance_matches_the_specification_fixture() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../../docs/spec/v0.1/conformance/source-concepts.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        let text = case["source"].as_str().unwrap();
        assert_eq!(
            rava_syntax::parse(&source(text)).is_ok(),
            case["accepted"].as_bool().unwrap(),
            "source envelope differs for {text:?}"
        );
    }
}
