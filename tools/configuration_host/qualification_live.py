"""Explicit pinned input orchestration for one pending target/profile pack."""
from contextlib import ExitStack
import os
import re

from .bounds import CaptureError
from .catalog_assembly import fields
from .catalog_objects import digest
from .catalog_publication import absolute
from .driver import Binding
from .inventory import DIR_FLAGS, MAX_PATH, Root, path
from .macos_cache import ActiveCache, CacheFamily
from .probe import _text
from .qualification_cases import Inputs
from .qualification_common import STAGES
from .qualification_compose import compose
from .qualification_host import facts, oci_image
from .qualification_inputs import Loaded
from .qualification_linux import LinuxQualification
from .qualification_macos import MacQualification
from .qualification_pack import publish

PATHS=('base','release','helper','standard','fixtures','tool','sysroot','resource','stages','destination')
ENTRIES={'aarch64-apple-darwin':('cc','ld','tapi','inspector','lto'),
         'aarch64-unknown-linux-gnu':('cc','ld','inspector','loader')}


def _bounded(value):
    if type(value) is not str or len(value)>MAX_PATH:
        raise CaptureError('live input text exceeds its scalar bound')
    return value


def _validate(options,budget):
    fields(options,('target','profile','paths','entries','helper_entry','provenance','regressions','image'))
    target=options['target']
    if type(target) is not str or target not in ENTRIES or options['profile'] not in ('development','release'):
        raise CaptureError('live qualification requires an explicit supported target and profile')
    fields(options['paths'],PATHS)
    fields(options['entries'],ENTRIES[target])
    for selected in options['paths'].values():
        absolute(_bounded(selected))
    for selected in options['entries'].values():
        path(_bounded(selected))
    path(_bounded(options['helper_entry']))
    provenance=options['provenance']
    fields(provenance,('source','build_command','helper_sha256'))
    if (type(provenance['source']) is not str or re.fullmatch(r'[0-9a-f]{40}',provenance['source']) is None
            or type(provenance['build_command']) is not list or not 1<=len(provenance['build_command'])<=4096):
        raise CaptureError('live helper requires exact source/build provenance')
    for argument in provenance['build_command']:
        _text(_bounded(argument))
    digest(provenance['helper_sha256'])
    regressions=options['regressions']
    if (type(regressions) is not dict or regressions.get('status')!='passed'
            or type(regressions.get('checks')) is not list or len(regressions['checks'])>65_536
            or 'entry-substitution' not in regressions['checks'] or 'candidate-appearance' not in regressions['checks']):
        raise CaptureError('live qualification requires the retained passed closure regressions')
    image=options['image']
    if image is not None:
        fields(image,('image','container'))
        if target!='aarch64-unknown-linux-gnu':
            raise CaptureError('OCI qualification evidence requires a Linux target')


def _stages(parent,budget,stack):
    budget.record(4096+24*MAX_PATH)
    roots={}
    for key,_ in STAGES:
        name='relocation-δ' if key=='relocation' else key
        parent.verify_root()
        os.mkdir(name,0o700,dir_fd=parent.fd)
        descriptor=os.open(name,DIR_FLAGS,dir_fd=parent.fd)
        try:
            expected=os.fstat(descriptor)
            root=stack.enter_context(Root(parent.canonical.rstrip('/')+'/'+name,budget))
            if (expected.st_dev,expected.st_ino)!=(root.root_identity.st_dev,root.root_identity.st_ino):
                raise CaptureError('qualification stage changed while its root was pinned')
            parent.verify_root();root.verify_root()
            roots[key]=root
        finally:
            os.close(descriptor)
    return roots


def _same_facts(expected,target,budget,image):
    before,records=budget.retained,budget.records
    observed=None
    try:
        observed=facts(target,budget,image)
        if observed!=expected:
            raise CaptureError('native host facts changed during qualification')
    finally:
        del observed
        budget.release(budget.retained-before)
        budget.release_records(budget.records-records)


def run(options,budget,probes,progress=lambda phase:None):
    """Options and inspection/regression records are caller-admitted owners.

    The caller retains Probes and the explicit stage directory on failure, and
    records its failed attempt before starting another run.
    """
    if probes.budget is not budget:
        raise CaptureError('live qualification requires one probe ledger')
    with budget.scratch(32*MAX_PATH+8192):
        _validate(options,budget)
    # Fixed coordinator frames/tables, selected canonical entry references and
    # the returned receipt remain in this owner for the complete live run.
    budget.record(16*1024)
    paths=options['paths'];target=options['target'];profile=options['profile']
    with ExitStack() as stack:
        roots={key:stack.enter_context(Root(paths[key],budget)) for key in PATHS if key!='destination'}
        progress('roots-pinned')
        loaded=Loaded(target,roots['base'],roots['release'])
        inputs=Inputs(loaded.base,loaded.records,roots['release'],roots['helper'],options['helper_entry'],
                      options['provenance']['helper_sha256'],roots['standard'],loaded.standard_identity,probes)
        image=options['image']
        image=oci_image(image['image'],image['container'],budget) if image is not None else None
        observed=facts(target,budget,image)
        entries={key:roots['tool'].capture_file(value)['path'] for key,value in options['entries'].items()}
        stage_roots=_stages(roots['stages'],budget,stack)
        bindings=[Binding(roots[key],role) for key,role in
                  (('tool','tool'),('sysroot','sysroot'),('resource','resource'))]
        progress('paired-inputs-checked')
        arguments=(inputs,roots['fixtures'],stage_roots,bindings,roots['tool'],roots['sysroot'],roots['resource'],entries)
        if target=='aarch64-apple-darwin':
            cache=CacheFamily(roots['tool'],ActiveCache())
            progress('cache-captured')
            qualification=MacQualification(*arguments,cache,profile)
        else:
            qualification=LinuxQualification(*arguments,profile)
        qualification.run()
        progress('five-stages-settled')
        _same_facts(observed,target,budget,image)
        pending=compose(qualification,loaded,observed,options['regressions'],options['provenance'])
        progress('pending-row-composed')
        def verify():
            roots['stages'].verify_root()
            loaded.verify();qualification._verify()
            _same_facts(observed,target,budget,image)
        receipt=publish(pending.assembly,pending.row,pending.checks,pending.inventories,
                        options['provenance'],probes,paths['destination'],verify)
        progress('pending-pack-published')
        return receipt
