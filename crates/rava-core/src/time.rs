//! Public clocks and calendars (Design 126).
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "start stopwatch",
        code: 358,
        parameters: &[("using", "Clock")],
        result: "Outcome<Rava.Time.Stopwatch,Rava.Time.TimerIssue>",
        effects: 8,
    },
    Operation {
        name: "elapsed time",
        code: 359,
        parameters: &[("of", "Rava.Time.Stopwatch"), ("using", "Clock")],
        result: "Outcome<Duration,Rava.Time.TimerIssue>",
        effects: 8,
    },
    Operation {
        name: "wait",
        code: 360,
        parameters: &[("for", "Duration"), ("using", "Clock")],
        result: "Outcome<Unit,Rava.Time.TimerIssue>",
        effects: 8,
    },
    Operation {
        name: "wait until",
        code: 361,
        parameters: &[("deadline", "Rava.IO.Deadline"), ("using", "Clock")],
        result: "Outcome<Unit,Rava.Time.TimerIssue>",
        effects: 8,
    },
    Operation {
        name: "start schedule",
        code: 362,
        parameters: &[
            ("every", "Duration"),
            ("missed", "Rava.Time.MissedTicks"),
            ("using", "Clock"),
        ],
        result: "Outcome<Rava.Time.Schedule,Rava.Time.TimerIssue>",
        effects: 8,
    },
    Operation {
        name: "wait for next tick",
        code: 363,
        parameters: &[("of", "Rava.Time.Schedule"), ("using", "Clock")],
        result: "Outcome<Rava.Time.Tick,Rava.Time.TimerIssue>",
        effects: 8,
    },
    Operation {
        name: "calendar context",
        code: 364,
        parameters: &[
            ("zone", "String"),
            ("gap", "GapPolicy"),
            ("overlap", "OverlapPolicy"),
            ("month_end", "MonthEndPolicy"),
        ],
        result: "Outcome<CalendarContext,CalendarIssue>",
        effects: 0,
    },
    Operation {
        name: "as civil time",
        code: 365,
        parameters: &[("value", "Instant"), ("using", "CalendarContext")],
        result: "Outcome<CivilTime,CalendarIssue>",
        effects: 0,
    },
    Operation {
        name: "as instant",
        code: 366,
        parameters: &[("value", "CivilTime"), ("using", "CalendarContext")],
        result: "Outcome<Instant,CalendarIssue>",
        effects: 0,
    },
    Operation {
        name: "civil date",
        code: 367,
        parameters: &[("value", "String")],
        result: "Outcome<Rava.Time.CivilDate,CalendarIssue>",
        effects: 0,
    },
    Operation {
        name: "make civil date",
        code: 368,
        parameters: &[("year", "Int"), ("month", "Nat"), ("day", "Nat")],
        result: "Outcome<Rava.Time.CivilDate,CalendarIssue>",
        effects: 0,
    },
    Operation {
        name: "date part",
        code: 369,
        parameters: &[("of", "CivilTime")],
        result: "Rava.Time.CivilDate",
        effects: 0,
    },
    Operation {
        name: "civil parts",
        code: 370,
        parameters: &[("of", "CivilTime")],
        result: "Rava.Time.CivilParts",
        effects: 0,
    },
    Operation {
        name: "date parts",
        code: 371,
        parameters: &[("of", "Rava.Time.CivilDate")],
        result: "Rava.Time.DateParts",
        effects: 0,
    },
    Operation {
        name: "weekday",
        code: 372,
        parameters: &[("of", "Rava.Time.CivilDate")],
        result: "Rava.Time.Weekday",
        effects: 0,
    },
    Operation {
        name: "days between",
        code: 373,
        parameters: &[
            ("from", "Rava.Time.CivilDate"),
            ("to", "Rava.Time.CivilDate"),
        ],
        result: "Int",
        effects: 0,
    },
    Operation {
        name: "advance date",
        code: 374,
        parameters: &[
            ("from", "Rava.Time.CivilDate"),
            ("months", "Int"),
            ("days", "Int"),
            ("month_end", "MonthEndPolicy"),
        ],
        result: "Outcome<Rava.Time.CivilDate,CalendarIssue>",
        effects: 0,
    },
    Operation {
        name: "render instant",
        code: 375,
        parameters: &[("value", "Instant")],
        result: "Outcome<String,Rava.Time.TimeTextIssue>",
        effects: 0,
    },
    Operation {
        name: "parse instant",
        code: 376,
        parameters: &[("from", "String")],
        result: "Outcome<Instant,Rava.Time.TimeTextIssue>",
        effects: 0,
    },
    Operation {
        name: "render civil time",
        code: 377,
        parameters: &[("value", "CivilTime")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "render civil date",
        code: 378,
        parameters: &[("value", "Rava.Time.CivilDate")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "render duration",
        code: 379,
        parameters: &[("value", "Duration")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "parse duration",
        code: 380,
        parameters: &[("from", "String")],
        result: "Outcome<Duration,Rava.Time.TimeTextIssue>",
        effects: 0,
    },
];

pub fn is_operation(code: u32) -> bool {
    OPERATIONS.iter().any(|operation| operation.code == code)
}

pub fn validate_operation<S: Schema>(
    schema: &S,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), VerificationError> {
    let operation = OPERATIONS
        .iter()
        .find(|operation| operation.code == code)
        .ok_or_else(|| err(V::UnknownCollectionOperation))?;
    if args.len() != operation.parameters.len() {
        return Err(err(V::CollectionArgumentCountMismatch));
    }
    for ((_, pattern), kind) in operation.parameters.iter().zip(args) {
        if *pattern == "Clock" {
            use rava_source::identity::{InlineType, ModuleIdentity, SymbolKind};
            let mismatch = || err(V::CollectionElementOrResultTypeMismatch);
            let identity = schema.nominal(*kind).ok_or_else(mismatch)?;
            if identity.declaration.module
                != (ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                })
                || identity.declaration.kind != SymbolKind::Builtin
                || identity.declaration.name != ["Clock"]
                || !identity.arguments.is_empty()
                || !identity.public
            {
                return Err(mismatch());
            }
            if !matches!(schema.type_form(*kind),Some(InlineType::Named { declaration, arguments, opaque:true }) if declaration == &identity.declaration && arguments.is_empty())
            {
                return Err(mismatch());
            }
        }
        crate::standard::validate_pattern(schema, &Pattern::parse(pattern), *kind)?;
    }
    crate::standard::validate_pattern(schema, &Pattern::parse(operation.result), out)
}
