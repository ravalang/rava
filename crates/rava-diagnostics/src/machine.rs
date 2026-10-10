use super::Sources;
use rava_source::{Diagnostic, Severity, Span, diagnostic::*, evidence::WriteProgress};
use serde_json::{Value, json};

pub fn location(sources: &Sources<'_>, span: Span) -> Value {
    let source = sources.get(span);
    let start = source.and_then(|s| s.position(span.range().start).ok());
    let end = source.and_then(|s| s.position(span.range().end).ok());
    json!({"source":source.map(|s|s.name()),"file_id":span.file().number(),"revision":span.revision().number(),"start":span.range().start,"end":span.range().end,
        "line":start.map(|p|p.line),"column":start.map(|p|p.scalar_column),"utf16_column":start.map(|p|p.utf16_column),
        "end_line":end.map(|p|p.line),"end_column":end.map(|p|p.scalar_column),"end_utf16_column":end.map(|p|p.utf16_column)})
}
pub fn explanation_json(sources: &Sources<'_>, e: &Explanation) -> Value {
    debug_assert!(
        e.validate().is_ok(),
        "incomplete production evidence: {e:?}"
    );
    let facts: Vec<_> = e.facts.iter().map(|f| {
        let value = match &f.value {
            FactValue::FailureReason { type_identity, case_identity } => json!({"kind":"failure_reason","type_identity":type_identity,"case_identity":case_identity}),
            FactValue::FailureContext { operation, origin, context_type } => json!({"kind":"failure_context","operation":operation,"origin":origin.name(),"context_type":context_type}),
            FactValue::WriteProgress { state } => json!({"kind":"write_progress","state":match state {
                WriteProgress::NoWrite => json!({"kind":"no_write"}),
                WriteProgress::PartialWrite { bytes } => json!({"kind":"partial_write","bytes":bytes.as_str()}),
                WriteProgress::CommitUnknown => json!({"kind":"commit_unknown"})
            }}),
            FactValue::ServiceProgress { state, receipt_present } => json!({"kind":"service_progress","state":state.name(),"receipt_present":receipt_present}),
            FactValue::PersistenceProgress { completed } => json!({"kind":"persistence_progress","completed":completed.name()}),
            FactValue::RuleResult { name, fingerprint, passed } => json!({"kind":"rule_result","name":name,"fingerprint":fingerprint,"passed":passed}),
            FactValue::PopulationObservation { visited, satisfied, failed, extent, total } => json!({"kind":"population_observation","visited":visited.as_str(),"satisfied":satisfied.as_str(),"failed":failed.as_str(),"extent":extent.name(),"total":total.as_ref().map(|n|n.as_str())}),
            FactValue::RelatedFailure { relation, root_fact } => json!({"kind":"related_failure","relation":relation.name(),"root_fact":root_fact}),
            FactValue::EvidenceOmitted { cause, amount } => json!({"kind":"evidence_omitted","cause":cause.name(),"amount":amount.as_ref().map(|n|n.as_str())}),
            FactValue::Invariant { phase, check, subject, expected, observed } => json!({"kind":"invariant", "phase":phase,"check":check,"subject":subject,"expected":expected,"observed":observed}),
            FactValue::Authority { grant, required, available, state } => json!({"kind":"authority","grant":grant,"required":required,"available":available,"state":state}),
            FactValue::Output { stage, stream, requested_bytes, written_bytes } => json!({"kind":"output", "stage":stage, "stream":stream, "requested_bytes":requested_bytes, "written_bytes":written_bytes}),
            FactValue::Publication{target,stage,published} => json!({"kind":"publication","target":target,"stage":stage,"published":published}),
            FactValue::Process{stage,failure,executable,launched,exit_code,signal,detail_truncated} => json!({"kind":"process","stage":stage,"failure":failure,"executable":executable,"launched":launched,"exit_code":exit_code,"signal":signal,"detail_truncated":detail_truncated}),
            FactValue::Document{format,context} => json!({"kind":"document","format":format,"context":context}),
            FactValue::Bounds{domain,minimum,maximum,observed} => json!({"kind":"bounds","domain":domain,"minimum":minimum,"maximum":maximum,"observed":observed}),
            FactValue::QueryStage{operation,input,output,row} => json!({"kind":"query_stage","operation":operation,"input":input,"output":output,"row":row}),
            FactValue::Selection{path,segment,owner,traversed} => json!({"kind":"selection","path":path,"segment":segment,"owner":owner,"traversed":traversed}),
            FactValue::Rule{name,subject} => json!({"kind":"rule","name":name,"subject":subject}),
            FactValue::Population{carrier,element,counting} => json!({"kind":"population","carrier":carrier,"element":element,"counting":counting}),
            FactValue::Control{operation,enclosing,required_exits} => json!({"kind":"control","operation":operation,"enclosing":enclosing,"required_exits":required_exits}),
            FactValue::TypePath(path) => json!({"kind":"type_path","path":path}),
            FactValue::Cycle{kind,nodes} => json!({"kind":"cycle","category":kind,"nodes":nodes}),
            FactValue::Effects{required,available} => json!({"kind":"effects","required":required,"available":available}),
            FactValue::Source{name,byte_offset,byte_length} => json!({"kind":"source","name":name,"byte_offset":byte_offset,"byte_length":byte_length}),
            FactValue::Syntax{expected,found} => json!({"kind":"syntax","expected":expected,"found":found}),
            FactValue::Insertion { expected } => json!({"kind":"insertion","expected_type":expected}),
            FactValue::ExpectedType{value,requirement} => json!({"kind":"expected_type","type":value,"requirement":requirement}),
            FactValue::ActualType(value) => json!({"kind":"actual_type","type":value}),
            FactValue::Binding{name,value_type,label} => json!({"kind":"binding","name":name,"type":value_type,"label":label}),
            FactValue::Name{spelling,namespace} => json!({"kind":"name","spelling":spelling,"namespace":namespace}),
            FactValue::Alternatives{namespace,owner,names} => json!({"kind":"alternatives","namespace":namespace,"owner":owner,"names":names}),
            FactValue::Symbol{name,namespace,value_type} => json!({"kind":"symbol","name":name,"namespace":namespace,"type":value_type}),
            FactValue::Signature{name,parameters,result,effects} => json!({"kind":"signature","name":name,"parameters":parameters,"result":result,"effects":effects}),
            FactValue::Shape{owner,members} => json!({"kind":"shape","owner":owner,"members":members}),
            FactValue::Arity{role,expected,actual} => json!({"kind":"arity","role":role,"expected":expected,"actual":actual}),
            FactValue::Operation(value) => json!({"kind":"operation","name":value}),
            FactValue::Cases{owner,covered,missing} => json!({"kind":"cases","owner":owner,"covered":covered,"missing":missing}),
            FactValue::Case { name, payload, covered } => json!({"kind":"case","name":name,"payload_type":payload,"covered":covered}),
            FactValue::Labels{accepted,supplied} => json!({"kind":"labels","accepted":accepted,"supplied":supplied}),
            FactValue::Transfer{name,path,operation,action,conditional} => json!({"kind":"transfer","name":name,"path":path,"operation":operation,"action":action.name(),"conditional":conditional}),
            FactValue::Budget{name,maximum,observed} => json!({"kind":"budget","name":name,"maximum":maximum,"observed":observed}),
            FactValue::Requirement{rule,detail} => json!({"kind":"requirement","rule":rule,"detail":detail}),
            FactValue::External{operation,detail} => json!({"kind":"external","operation":operation,"detail":detail}),
        };
        json!({"value":value,"clipped_fields":f.clipped_fields,"origin":f.origin.map(|s|location(sources,s)),"knowledge":match f.knowledge{Knowledge::Established=>"established",Knowledge::Incomplete=>"incomplete",Knowledge::Conflicting=>"conflicting"}})
    }).collect();
    json!({"schema_version":ANALYSIS_SCHEMA_VERSION,"source_presentation": match e.source_presentation {SourcePresentation::Excerpt=>"excerpt",SourcePresentation::LocationOnly=>"location_only"},"reason":e.reason.id(),"family":e.family.name(),"facts":facts,"causes":e.causes,"assistance_truncated":e.assistance_truncated,"assistance_work":e.assistance_work,
        "proposals":e.proposals.iter().map(|p|json!({"kind":match p.kind{ProposalKind::Hint=>"hint",ProposalKind::Example=>"example",ProposalKind::Template=>"template"},
            "message":p.message,"preview":p.preview,"preview_changes":p.preview_changes.iter().map(|r|[r.start,r.end]).collect::<Vec<_>>(),"assumption":p.assumption,"evidence":p.evidence,
            "edits":p.edits.iter().map(|e|json!({"location":location(sources,e.span),"replacement":e.replacement})).collect::<Vec<_>>(),
            "validation":p.validation.map(|(scope,result)|json!({"scope":match scope{ValidationScope::Constraint=>"constraint",ValidationScope::EnclosingBody=>"enclosing_body"},"result":match result{ValidationResult::Checked=>"checked",ValidationResult::Incomplete=>"incomplete"},
                "source_revisions":if e.validation_sources.is_empty() { p.edits.iter().map(|e|e.span).collect::<Vec<_>>() } else { e.validation_sources.clone() }.iter().map(|s|json!({"file_id":s.file().number(),"revision":s.revision().number()})).collect::<Vec<_>>()}))
        })).collect::<Vec<_>>()})
}
pub fn diagnostic_json(sources: &Sources<'_>, d: &Diagnostic) -> Value {
    let primary = d.labels.iter().find(|l| l.primary).or(d.labels.first());
    let labels: Vec<_> = d
        .labels
        .iter()
        .map(|l| {
            let mut value = location(sources, l.span);
            value["primary"] = json!(l.primary);
            value["message"] = json!(l.message);
            value
        })
        .collect();
    json!({"code":d.code,"rule":d.rule,"severity":match d.severity{Severity::Error=>"error",Severity::Warning=>"warning"},
        "message":d.message,"presentation_clipping":{"message":d.presentation_clipping.message,"notes":(0..d.notes.len()).map(|i|d.presentation_clipping.notes.get(i).copied().unwrap_or(false)).collect::<Vec<_>>()},"source":primary.and_then(|l|sources.get(l.span)).map(|s|s.name()),"labels":labels,"notes":d.notes,
        "explanation":d.explanation.as_ref().map(|e|explanation_json(sources,e))})
}
