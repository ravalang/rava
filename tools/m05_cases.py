"""Contract-derived source corpus and explicit M05 coverage obligations."""
from __future__ import annotations

from dataclasses import dataclass, replace
from fractions import Fraction
import random
from typing import List, Optional, Tuple

from m05_oracles import MODES, SEED, UNITS, decimal_literal, rounded


@dataclass(frozen=True)
class Case:
    name: str
    source: str
    output: Optional[str] = 'true\n'
    diagnostic: Optional[str] = None
    rules: Tuple[str, ...] = ()
    # Diagnostic keys are bound to published names, never inferred from failures.
    diagnostic_key: Optional[str] = None
    elaboration: Optional[str] = None
    verification_layer: str = "semantic"
    later_milestone: Optional[str] = None
    later_diagnostic: Optional[str] = None


def function(body: str, result: str = 'Bool', name: str = 'main',
             parameters: str = '', effects: str = '') -> str:
    requirement = ' requires [' + effects + ']' if effects else ''
    return 'def '+name+'('+parameters+') ret '+result+requirement+' =\n'+''.join(
        '  '+line+'\n' for line in body.rstrip().split('\n'))


def string(value: str) -> str:
    return '"'+''.join('\\'+char if char in '\\"' else
                       '\\n' if char == '\n' else '\\r' if char == '\r' else
                       '\\t' if char == '\t' else '\\u{'+format(ord(char), 'x')+'}'
                       if ord(char) < 32 else char for char in value)+'"'


def outcome_bool(expression: str, success: str = 'true', failure: str = 'false') -> str:
    return ('when '+expression+'\n  is perfect with value then\n    yield '+success+
            '\n  is imperfect with reason then\n    yield '+failure)


def fixed_cases() -> List[Case]:
    cases = []
    def good(name, body, rules, result='Bool', expected='true\n'):
        cases.append(Case(name, function(body, result), expected, rules=rules))
    def bad(name, source, key='type', rules=('R053',)):
        cases.append(Case(name, source, None, rules=rules, diagnostic_key=key))

    for unit, scale in UNITS.items():
        for spelling in (unit, unit+'s'):
            for amount in (0, 1, 2, 2**64+1, 10**90+17):
                good('duration_'+spelling+'_'+str(amount),
                     'return '+str(amount)+' '+spelling+' is '+str(amount*scale)+' nanoseconds', ('R050',))
    for expression in ('-1 second', '1 + 1 second', '1 second + 1 second',
                       '1 second + call encode utf8(from: "x")'):
        bad('duration_bad_add_'+str(len(cases)), function('return '+expression, 'Duration'), rules=('R050',))

    for index, value in enumerate(('', 'ASCII', 'Olá, Rava! 🙂', 'e\u0301', '\x00\r\n\t', 'a'*4096)):
        expr = 'call decode utf8(from: call encode utf8(from: '+string(value)+'))'
        good('utf8_roundtrip_'+str(index), 'return '+outcome_bool(expr, 'value is '+string(value)), ('R067',))
    for index, path in enumerate(('', '/absolute', '../outside', 'inside/../outside', '\x00', 'a\x00b', 'a\\b')):
        good('path_reject_'+str(index), 'return '+outcome_bool('call path(value: '+string(path)+')', 'false', 'true'), ('R054',))
    for index, path in enumerate(('file', 'nested/file', './file', 'nested/./file', 'espaço/🙂')):
        good('path_accept_'+str(index), 'return '+outcome_bool('call path(value: '+string(path)+')'), ('R054',))

    for value in map(Fraction, ('-2.5','-1.5','-0.5','0','0.5','1.5','2.5','-1.005','1.005','999999999999999999.995')):
        for places in (0, 2):
            for mode in MODES:
                name = 'round_'+str(len(cases))
                expected = decimal_literal(rounded(value, places, mode))
                expr = ('call round number(value: '+decimal_literal(value)+', places: call size(of: ['+
                        ', '.join('0' for _ in range(places))+']), mode: RoundingMode.'+mode+')')
                # Explicit Int list type removes empty-list inference ambiguity.
                body = 'let places as List of Int be ['+', '.join('0' for _ in range(places))+']\n'
                expr = expr.replace('call size(of: ['+', '.join('0' for _ in range(places))+'])', 'call size(of: places)')
                good(name, body+'return '+expr+' is '+expected, ('R009','R050'))
    good('approximate_overflow', 'return '+outcome_bool('call approximate(value: 1.0e400)', 'false',
         'reason is FloatIssue.Overflow'), ('R009',))
    good('approximate_finite', 'return '+outcome_bool('call approximate(value: 0.1)'), ('R009',))

    for operation, parameters, body in (
        ('new', 'using authority of State', 'return call new cell(value: 42, using: authority)'),
        ('read', 'from cell of Cell of (Int)', 'return call read cell(from: cell)'),
        ('write', 'to cell of Cell of (Int)', 'return call write cell(to: cell, value: 1)'),
    ):
        result = {'new':'Cell of (Int)', 'read':'Int', 'write':'Unit'}[operation]
        bad('cell_pure_'+operation, function(body, result, 'bad', parameters)+function('return true'), 'effect', ('R049','R053'))
    bad('clock_pure', function('return call now(using: clock)', 'Outcome of Instant because ClockIssue',
        'bad', 'using clock of Clock')+function('return true'), 'effect', ('R051','R053'))
    for typename in ('State','FileRead','FileWrite','Clock','Cell of (Int)'):
        label = typename.replace(' ', '_')
        bad('opaque_compare_'+label, function('return handle is handle', 'Bool', 'bad',
            'handle of '+typename)+function('return true'), 'type', ('R049','R054'))
        # Construction and JSON-hole failures must be semantic, not parse failures.
        if ' ' not in typename:
            bad('opaque_forge_'+label, function('let forged be '+typename+' {}\nreturn true'), 'type', ('R054',))
        bad('opaque_serialize_'+label, function('let document be json"""${handle}"""\nreturn true',
            'Bool', 'bad', 'handle of '+typename)+function('return true'), 'serialization', ('R054',))
        cases[-1] = replace(cases[-1], diagnostic="E_UNAVAILABLE", diagnostic_key=None,
                            verification_layer="availability", later_milestone="M06",
                            later_diagnostic="E_TYPE")
    bad('cell_forged_storage', function('let forged as Cell of (Int) be Cell { _task: 0, _grant: 0, _value: 1 }\nreturn true'), 'type', ('R049','R054'))
    bad('cell_fixed_content_type', function('return call write cell(to: cell, value: "wrong")', 'Unit',
        'bad', 'cell of Cell of (Int)', 'State')+function('return true'), 'type', ('R049',))
    bad('cell_effectful_reusable_as_pure', function(
        'let callback as Function() ret (Int) requires [] be function() ret Int requires [State] =\n'
        '  return call read cell(from: cell)\nreturn true', 'Bool', 'bad', 'cell of Cell of (Int)', 'State')+
        function('return true'), 'effect', ('R049','R053'))
    return cases


def generated_cases(count: int = 64, seed: int = SEED) -> List[Case]:
    if not 0 <= count <= 4096:
        raise ValueError('generated count outside 0..4096')
    rng = random.Random(seed)
    result = []
    for index in range(count):
        value = Fraction(rng.randrange(-10**30, 10**30), 10**rng.randrange(1, 12))
        places = rng.randrange(0, 8)
        mode = rng.choice(MODES)
        body = ('let digits as List of Int be ['+', '.join('0' for _ in range(places))+']\nreturn '
                'call round number(value: '+decimal_literal(value)+', places: call size(of: digits), mode: RoundingMode.'+
                mode+') is '+decimal_literal(rounded(value, places, mode)))
        result.append(Case('generated_round_'+str(index), function(body), rules=('R009',)))
        # A known, structurally valid negative, not random garbage accepted as rejection.
        wrong = body.replace('mode: RoundingMode.'+mode, 'mode: true')
        result.append(Case('generated_wrong_round_mode_'+str(index), function(wrong), None,
                           rules=('R015',), diagnostic_key='type'))
    return result


# These are required semantic obligations. A pending item remains visible in reports;
# its status can change only when an actual bound source/host test is added.
OBLIGATIONS = {
    'cells': {
        'rules': ['R049','R053','R054'],
        'source': ['named_closure_capture_read_update', 'nested_aggregate_contents', 'closure_cell_cycle',
                   'repeated_replacement_bounded_memory', 'pure_query_rejected', 'guard_rejected',
                   'rule_rejected', 'transitive_task_capture_rejected'],
        'host': ['task_identity_checked', 'cycles_reclaimed', 'revoked_state_fault'],
    },
    'streams': {
        'rules': ['R052','R056'],
        'source': ['success_end', 'interruption', 'close_success_consumes', 'close_failure_consumes',
                   'early_return_cleanup', 'propagation_cleanup', 'skip_cleanup', 'stop_cleanup',
                   'repeat_next_cleanup', 'repeat_finish_cleanup', 'branch_leak', 'double_close',
                   'use_after_move', 'aggregate_move', 'pattern_guard_fallthrough', 'list_ownership',
                   'repeated_field_extraction', 'reusable_capture_rejected', 'forward_owner',
                   'return_owner', 'valid_consumption', 'unconsumed_outcome', 'set_rejected',
                   'comparison_rejected', 'file_byte_stream'],
        'host': ['external_close_typed', 'close_failure_consumes', 'partial_batch'],
    },
    'files': {
        'rules': ['R054','R056','R067'],
        'source': ['read_transform_create_receipt', 'replace_matching_hash', 'replace_conflict',
                   'create_preserves_existing', 'accepted_written_durable', 'unsupported_durable',
                   'absent_grant', 'mismatched_grant', 'duplicate_grant', 'unknown_grant',
                   'compiler_cwd_independent', 'relocated_binary', 'no_automatic_authority',
                   'nested_directories', 'absolute_traversal_nul_backslash', 'symlink_input',
                   'symlink_parent', 'hardlink_input', 'fifo_bounded', 'read_limit', 'write_limit',
                   'missing_input', 'malformed_utf8', 'no_temp_leaks'],
        'host': ['denied_grant', 'revoked_grant', 'attenuation', 'read_growth_limit',
                 'partial_read', 'no_write', 'partial_write', 'commit_unknown',
                 'durability_sync_failure', 'cooperating_writer_conflict',
                 'target_identity_race', 'symlink_swap_race', 'hardlink_alias_conflict'],
    },
    'time': {
        'rules': ['R050','R051'],
        'source': ['epoch_arbitrary_precision', 'add_arbitrary_precision', 'elapsed_zero',
                   'elapsed_reversed', 'series_stable_order', 'series_duplicate_pair',
                   'window_half_open', 'window_zero', 'window_reversed', 'recent_half_open',
                   'invalid_civil', 'leapsecond_rejected', 'leap_years', 'month_year_edges',
                   'signed_calendar_period', 'every_gap_policy', 'every_overlap_policy',
                   'every_month_end_policy', 'pinned_tzdb', 'unknown_tzdb', 'unknown_zone'],
        'host': ['clock_unavailable', 'clock_fixed_readings'],
    },
    'numeric_batch': {
        'rules': ['R009','R053'],
        'source': ['round_receipt_original_rounded', 'approximate_ties_even', 'approximate_add_overflow',
                   'nan_comparison_false', 'explicit_tolerance', 'collect_indices', 'partition_order',
                   'until_first_failure', 'unattempted_suffix', 'empty_batches',
                   'compound_file_cell_batch', 'written_argument_effect_order'],
        'host': [],
    },
}


def obligations() -> list:
    return [dict(name=domain+'/'+name, category=kind, rules=data['rules'], status='pending',
                 detail='runtime evidence pending; source coverage and unresolved bindings are recorded separately' if kind == 'source' else
                        'coordinator deterministic Rust host evidence required')
            for domain, data in OBLIGATIONS.items() for kind in ('source','host') for name in data[kind]]
