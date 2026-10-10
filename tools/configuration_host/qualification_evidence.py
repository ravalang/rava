"""Project settled native observations into the catalog's seven check records."""
import hashlib
import re

from .bounds import CaptureError
from .catalog_assembly import CHECKS
from .catalog_objects import digest
from .inventory import MAX_PATH
from .qualification_common import HOSTILE, STAGES


def _bytes(value, budget):
    budget.hash(len(value))
    return {'bytes':len(value), 'sha256':hashlib.sha256(value).hexdigest()}


def _result(value, budget):
    value.require_success()
    return {'arguments':list(value.arguments), 'environment':dict(value.environment),
            'cwd':value.cwd, 'exit_code':value.exit_code, 'failure':value.failure,
            'elapsed_ms':value.elapsed_ms, 'stdout':_bytes(value.stdout,budget),
            'stderr':_bytes(value.stderr,budget)}


def _case(completed, budget):
    prepared = completed.prepared
    if not completed.link_inputs.runtime_observed:
        raise CaptureError('qualification evidence requires its observed paired runtime')
    prepared.native_result(completed.native)
    source = prepared.case.source.decode('utf-8')
    return {'key':completed.key, 'case':prepared.case.name, 'directory':prepared.stage.canonical,
            'source':{'text':source, **prepared.source}, 'llvm':prepared.llvm,
            'expected_stdout':prepared.case.expected.decode('utf-8'),
            'helper_receipt':prepared.helper_receipt,
            'helper':_result(prepared.helper_result,budget),
            'check':_result(prepared.check_result,budget),
            'reference':_result(prepared.reference_result,budget),
            'compile':_result(completed.compile,budget), 'link':_result(completed.link,budget),
            'native':_result(completed.native,budget),
            'executable':prepared.stage.files['program'],
            'runtime_observed':completed.link_inputs.runtime_observed,
            'link_input_rows':len(completed.link_inputs.rows)}


def _closure(qualification, regressions):
    shared = {'regressions':regressions,
              'loader_files':len(qualification.namespace['files']),
              'loader_queries':len(qualification.namespace['searches']),
              'final_content_revalidated':True}
    if qualification.inputs.base['target'] == 'aarch64-apple-darwin':
        closure = qualification.closure
        return {**shared,'cache_uuid':closure.cache.identity,
                'cache_files':len(closure.cache.members), 'images':len(closure.graph.files),
                'edges':closure.graph.edge_count, 'contexts':len(closure.graph.contexts),
                'physical_depth':closure.graph.depth(), 'sdk_files':len(qualification.stubs.files)}
    if qualification.inputs.base['target'] == 'aarch64-unknown-linux-gnu':
        closures = qualification.closures
        if len(closures) != len(STAGES):
            raise CaptureError('Linux evidence requires every stage-owned ELF closure')
        return {**shared,'elf_inputs':sum(len(value.files) for value in closures),
                'edges':sum(len(value.edges) for value in closures),
                'contexts':sum(len(value.contexts) for value in closures),
                'physical_depth':max(value.depth() for value in closures),
                'gnu_inputs':sum(node.kind in ('script','archive') for value in closures for node in value.files)}
    raise CaptureError('qualification evidence target is unsupported')


def outcomes(row, qualification, regressions, provenance):
    """Caller retains the passed regression receipt and paired build provenance.

    Complete raw Probe results remain in the platform report. These compact
    catalog records bind their exact byte digests, selected commands and results.
    """
    if (not qualification.settled or len(qualification.results) != len(STAGES)
            or tuple(result.key for result in qualification.results) != tuple(key for key,_ in STAGES)):
        raise CaptureError('catalog evidence requires all five settled native stages')
    inputs, budget = qualification.inputs, qualification.budget
    qualification._verify()
    if (row.target != inputs.base['target'] or row.profile != qualification.profile
            or row.compiler_artifact != inputs.base['artifacts']['compiler']):
        raise CaptureError('catalog evidence row differs from its qualified release and profile')
    if (type(regressions) is not dict or regressions.get('status') != 'passed'
            or not {'entry-substitution','candidate-appearance'} <= set(regressions.get('checks', ()))):
        raise CaptureError('tool closure evidence needs its passed substitution and appearance checks')
    if type(provenance) is not dict or set(provenance) != {'source','build_command','helper_sha256'}:
        raise CaptureError('qualification requires the paired helper build provenance')
    if (type(provenance['source']) is not str or re.fullmatch(r'[0-9a-f]{40}',provenance['source']) is None
            or type(provenance['build_command']) is not list or not 1 <= len(provenance['build_command']) <= 4096):
        raise CaptureError('helper provenance requires its full source commit and build command')
    for argument in provenance['build_command']:
        if type(argument) is not str or '\0' in argument or len(argument.encode()) > MAX_PATH:
            raise CaptureError('helper build argument exceeds its text bound')
    digest(provenance['helper_sha256'])
    if provenance['helper_sha256'] != inputs.helper.files[inputs.helper_entry]['digest']:
        raise CaptureError('helper provenance differs from the captured executable')
    # All argv/environment strings and file rows already have retained owners.
    # Reserve new pointer tables, result dictionaries, digests and source text.
    amount = 64 * 1024 + sum(8 * len(result.prepared.case.source) +
                            128 * sum(len(value.arguments) + len(value.environment) for value in
                                      (result.prepared.helper_result,result.prepared.check_result,
                                       result.prepared.reference_result,result.compile,result.link,result.native))
                            for result in qualification.results)
    budget.record(amount)
    cases = [_case(result,budget) for result in qualification.results]
    compiler = inputs.release.files['bin/rava']
    runtime = inputs.release.files['bin/librava_runtime.a']
    helper = inputs.helper.files[inputs.helper_entry]
    details = {
        'compiler-identity':{'compiler':compiler, 'runtime':runtime, 'helper':helper,
                             'provenance':provenance, 'receipt':cases[0]['helper_receipt']},
        'reference':{'cases':cases[:3]},
        'native':{'cases':cases},
        'standard':{'manifest':inputs.standard_manifest, 'files':len(inputs.standard.files),
                    'case':cases[1]},
        'relocation':{'original':cases[1], 'relocated':cases[3], 'normalized_settings_equal':True},
        'environment':{'hostile_parent':HOSTILE, 'case':cases[4]},
        'tool-closure':_closure(qualification,regressions)}
    return {key:{'schema':'rava.host-qualification-check', 'version':1,
                 'target':row.target, 'profile':row.profile, 'key':key, 'status':'passed',
                 'toolchain_digest':row.toolchain_digest, 'compiler_artifact':row.compiler_artifact,
                 'details':details[key]} for key in sorted(CHECKS)}
