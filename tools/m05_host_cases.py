"""Concrete deterministic Rust-host acceptance requests for coordinator execution.

These are input/observation contracts, independent of any test-host API spelling.
A prepared scenario is not executed evidence. Races act only on owned fixture paths.
"""
from __future__ import annotations
import hashlib


def digest(value):
    return hashlib.sha256(value).hexdigest()


def host_cases():
    payload=b'abcdef'
    original=b'original'
    return [
        dict(name='partial_read',rules=['R054','R067'],
             setup=dict(content_hex=payload.hex(),maximum_bytes=6,interrupt_after=3),
             action='read with deterministic adapter interruption',
             expected=dict(situation='Interrupted',content_hex=b'abc'.hex(),bytes_read=3)),
        dict(name='read_growth_limit',rules=['R054'],
             setup=dict(initial_hex=b'ab'.hex(),maximum_bytes=4,append_after_first_chunk_hex=b'cdef'.hex()),
             action='grow owned regular file after initial size check',expected=dict(situation='TooLarge',perfect_forbidden=True)),
        dict(name='write_before_mutation',rules=['R056'],
             setup=dict(content_hex=payload.hex(),failure='before staging write',target='absent'),
             action='save',expected=dict(situation='Interrupted',state='NoWrite',target='absent',staging_residue=[])),
        dict(name='write_staging_interrupted',rules=['R056'],
             setup=dict(content_hex=payload.hex(),interrupt_after=3,target='absent'),
             action='save through staged publication',expected=dict(situation='Interrupted',state='NoWrite',target='absent',staging_residue=[])),
        dict(name='write_partial_adapter',rules=['R056','R067'],
             setup=dict(content_hex=payload.hex(),interrupt_after=3,adapter='explicit direct-write test adapter'),
             action='write under adapter contract exposing partial destination writes',
             expected=dict(situation='Interrupted',state='PartialWrite',bytes=3,sha256=digest(b'abc'))),
        dict(name='write_after_publication',rules=['R056'],
             setup=dict(content_hex=payload.hex(),failure='directory sync after publication',persistence='Durable'),
             action='save',expected=dict(situation='Interrupted',state='CommitUnknown',perfect_forbidden=True)),
        dict(name='unsupported_durability',rules=['R056'],
             setup=dict(content_hex=payload.hex(),durable_supported=False,persistence='Durable'),
             action='save',expected=dict(situation='UnsupportedGuarantee',target='absent')),
        dict(name='revoked_read',rules=['R054'],setup=dict(content_hex=payload.hex(),grant='issue then revoke'),
             action='read with revoked handle',expected=dict(situation='Denied',read_bytes=0)),
        dict(name='denied_write',rules=['R054'],setup=dict(original_hex=original.hex(),grant='denied'),
             action='replace',expected=dict(situation='Denied',actual_sha256=digest(original))),
        dict(name='attenuation',rules=['R054'],setup=dict(root='owned/root',child_root='owned/root/sub',parent_limit=8,child_limit=4),
             action='attempt widening roots, bytes and operations',expected=dict(widening_rejected=True)),
        dict(name='stream_external_close',rules=['R052','R056'],setup=dict(items=[1,2],external_close_after_pulls=1),
             action='pull once, externally close, pull legally',expected=dict(first=1,second_situation='Closed')),
        dict(name='stream_interruption',rules=['R052'],setup=dict(items=[1,2,3],interrupt_before_index=1),
             action='pull sequentially then consume close result',expected=dict(present=[1],next_situation='Interrupted')),
        dict(name='stream_close_failure',rules=['R052','R056'],setup=dict(items=[1],close_failure=True),
             action='close then attempt raw host use of same identity',expected=dict(close_situation='Failed',owner_consumed=True)),
        dict(name='competing_replace',rules=['R054','R056'],setup=dict(original_hex=original.hex(),expected=digest(original),writers=[b'left'.hex(),b'right'.hex()]),
             action='barrier-start two cooperating publishers with identical expected hash',
             expected=dict(perfect_count=1,conflict_count=1,actual_is_one_complete_writer=True,staging_residue=[])),
        dict(name='target_identity_change',rules=['R054','R056'],setup=dict(original_hex=original.hex(),replacement_same_bytes_new_inode=True),
             action='replace owned target at validation barrier before publication identity check',
             expected=dict(situation='Conflict',replacement_preserved=True)),
        dict(name='symlink_swap',rules=['R054'],setup=dict(owned_outside_hex=original.hex()),
             action='swap owned path component with symlink at traversal barrier',
             expected=dict(outside_read_forbidden=True,outside_sha256=digest(original))),
        dict(name='hardlink_alias_conflict',rules=['R054','R056'],setup=dict(original_hex=original.hex(),aliases=['owned/a','owned/b']),
             action='mutate through second hardlink before expected-hash validation',
             expected=dict(situation='Conflict',replacement_forbidden=True)),
        dict(name='cell_cycle_reclamation',rules=['R049'],setup=dict(iterations=10000,live_value_budget=512,cycle='Cell -> closure -> same Cell'),
             action='create, invoke and release each cycle before next iteration',
             expected=dict(last_result=42,bounded_live_graph=True)),
        dict(name='cell_wrong_task',rules=['R049','R067'],setup=dict(owner_task=1,caller_task=2),
             action='read/write via explicit test API with foreign task identity',expected=dict(host_fault=True,mutation=False)),
        dict(name='transitive_task_capture',rules=['R049','R052','R053'],
             setup=dict(captures=['Cell','record containing Cell','list of closures containing Cell','Stream','variant containing Stream']),
             action='invoke compiler transferability validator before scheduler admission',
             expected=dict(rejected_captures=5,shareable_attenuated_grants_accepted=True)),
        dict(name='clock_unavailable',rules=['R051'],setup=dict(clock='unavailable'),action='now',expected=dict(situation='Unavailable')),
        dict(name='clock_exact',rules=['R051'],setup=dict(readings=[-10**100,0,10**100]),action='three explicit now calls',expected=dict(nanoseconds=[-10**100,0,10**100])),
        dict(name='calendar_overlap_distinct_instants',rules=['R051'],
             setup=dict(version='jiff-tzdb-0.1.8',zone='America/New_York',civil='2024-11-03T01:30:00',gap='Reject',month_end='Constrain'),
             action='resolve using Earlier and Later through explicit calendar test API',
             expected=dict(earlier_epoch_seconds=1730611800,later_epoch_seconds=1730615400,difference_seconds=3600)),
    ]
