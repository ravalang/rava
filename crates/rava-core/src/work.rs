//! Closed contracts for the verified Rava.Work source (Design 63, sections 5
//! and 6; Design 112, WP06 increment 4). Ports is the module's closed type
//! whose handle the runtime checks on every use; `run workers` is verified as
//! its own operation, like a task batch, because its plans carry closures.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};
use rava_source::identity::{ModuleIdentity, SymbolKind};

/// The Task effect's bit.
const TASK_EFFECT: u16 = 1 << 7;
/// Every language 0.0.2 effect: work callbacks may use any of them.
pub const WORK_EFFECTS: u16 = 0x3ff;

pub const OPERATIONS: &[Operation] = &[
    Operation {
        code: 144,
        name: "send item",
        parameters: &[
            ("value", "I"),
            ("to", "String"),
            ("using", "Rava.Work.Ports<I>"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Work.SendReceipt,Rava.Work.ChannelIssue>",
        effects: TASK_EFFECT,
    },
    Operation {
        code: 145,
        name: "receive item",
        parameters: &[
            ("from", "String"),
            ("using", "Rava.Work.Ports<I>"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Option<I>,Rava.Work.ChannelIssue>",
        effects: TASK_EFFECT,
    },
    Operation {
        code: 146,
        name: "finish sending",
        parameters: &[("on", "String"), ("using", "Rava.Work.Ports<I>")],
        result: "Outcome<Unit,Rava.Work.ChannelIssue>",
        effects: TASK_EFFECT,
    },
    Operation {
        code: 147,
        name: "close ports",
        parameters: &[("ports", "Rava.Work.Ports<I>")],
        result: "Rava.Work.PortCloseReceipt",
        effects: TASK_EFFECT,
    },
];

/// `run workers`, which lowers to the core `Workers` operation.
pub const RUN_WORKERS: Operation = Operation {
    code: 148,
    name: "run workers",
    parameters: &[
        ("in", "List<Rava.Work.WorkerPlan<I,T,E>>"),
        ("channels", "List<Rava.Work.ChannelPlan>"),
        ("maximum", "Nat"),
        ("wait", "Rava.IO.Wait"),
        ("using", "TaskAuthority"),
    ],
    result: "Outcome<Rava.Work.WorkReport<T,E>,Rava.Work.WorkFailure<T,E>>",
    effects: WORK_EFFECTS,
};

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
    crate::standard::validate_operation_patterns(schema, operation, args, out)
}

/// Whether `kind` is the bundled `Rava.Work.<name>` declaration.
fn work_type<S: Schema>(schema: &S, kind: u32, name: &str) -> Option<Vec<u32>> {
    let nominal = schema.nominal(kind)?;
    (nominal.declaration.module
        == (ModuleIdentity::Standard {
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            domain: "Rava.Work".into(),
        })
        && nominal.declaration.kind == SymbolKind::Record
        && nominal.declaration.name == [name]
        && nominal.public)
        .then_some(nominal.arguments)
}

/// Verify a `Workers` operation: its five arguments, its result, and its
/// dispatcher, which takes a plan's `work` closure and that worker's Ports and
/// returns the closure's Outcome.
pub fn validate_workers<S: Schema>(
    schema: &S,
    args: &[u32],
    out: u32,
    closure: u32,
    ports: u32,
    callback_result: u32,
) -> Result<(), VerificationError> {
    if args.len() != RUN_WORKERS.parameters.len() {
        return Err(err(V::InvalidTaskOperationDimensions));
    }
    // The plan list's element is WorkerPlan<I,T,E>, whose work field is the
    // dispatcher's closure; its other fields are the channel names.
    let plans = schema
        .cases(args[0])
        .ok_or_else(|| err(V::TaskListAndCallableDispatcherDiffer))?;
    let link = plans
        .get(1)
        .and_then(|(_, payload)| *payload)
        .ok_or_else(|| err(V::TaskListAndCallableDispatcherDiffer))?;
    let plan = schema
        .fields(link)
        .and_then(|fields| fields.first().map(|(_, kind)| *kind))
        .ok_or_else(|| err(V::TaskListAndCallableDispatcherDiffer))?;
    let arguments = work_type(schema, plan, "WorkerPlan")
        .ok_or_else(|| err(V::TaskListAndCallableDispatcherDiffer))?;
    let fields = schema
        .fields(plan)
        .ok_or_else(|| err(V::TaskListAndCallableDispatcherDiffer))?;
    if arguments.len() != 3
        || fields.len() != 3
        || fields[0].0 != "sends"
        || fields[1].0 != "receives"
        || fields[2] != ("work".into(), closure)
        || schema.role(closure) != 5
    {
        return Err(err(V::TaskListAndCallableDispatcherDiffer));
    }
    let names = Pattern::parse("List<String>");
    for field in &fields[..2] {
        crate::standard::validate_pattern(schema, &names, field.1)?;
    }
    // Bind I, T and E from the plan, then check every other kind with them.
    let bound = Operation {
        code: RUN_WORKERS.code,
        name: RUN_WORKERS.name,
        parameters: &[
            ("i", "I"),
            ("t", "T"),
            ("e", "E"),
            ("channels", "List<Rava.Work.ChannelPlan>"),
            ("maximum", "Nat"),
            ("wait", "Rava.IO.Wait"),
            ("using", "TaskAuthority"),
            ("ports", "Rava.Work.Ports<I>"),
            ("result", "Outcome<T,E>"),
        ],
        result: RUN_WORKERS.result,
        effects: RUN_WORKERS.effects,
    };
    crate::standard::validate_operation_patterns(
        schema,
        &bound,
        &[
            arguments[0],
            arguments[1],
            arguments[2],
            args[1],
            args[2],
            args[3],
            args[4],
            ports,
            callback_result,
        ],
        out,
    )
}
