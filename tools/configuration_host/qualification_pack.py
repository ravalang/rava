"""Publish one settled host row and its original evidence for review."""
import hashlib
import os
from pathlib import Path

from .bounds import CaptureError
from .catalog_assembly import CHECKS, fields, ordered
from .catalog_objects import digest, encode, measure
from .catalog_publication import PHYSICAL, _same_directory, _settle_file, _write, absolute
from .inventory import DIR_FLAGS, MAX_PATH, Root, path


def _validate(assembly, row, checks, inventories, provenance, probes):
    objects = assembly.objects.values
    if (assembly.pending.get((row.target,row.profile)) is not row or len(assembly.pending) != 1 or assembly.rows
            or set(assembly.bases) != {row.target}
            or any(value.kind in ('qualification','evidence') for value in objects.values())):
        raise CaptureError('pending pack requires one unqualified captured host row')
    if set(checks) != CHECKS:
        raise CaptureError('pending pack requires the exact seven check records')
    for key,check in checks.items():
        fields(check,('schema','version','target','profile','key','status',
                      'toolchain_digest','compiler_artifact','details'))
        if (check['schema'] != 'rava.host-qualification-check' or type(check['version']) is not int
                or check['version'] != 1 or check['target'] != row.target or check['profile'] != row.profile
                or check['key'] != key or check['status'] != 'passed'
                or check['toolchain_digest'] != row.toolchain_digest
                or check['compiler_artifact'] != row.compiler_artifact):
            raise CaptureError('pending check differs from its captured row')
    if (checks['compiler-identity']['details'].get('provenance') != provenance
            or type(provenance) is not dict):
        raise CaptureError('pending source/build provenance differs from its check')
    if type(inventories) is not list or len(inventories) > 4096:
        raise CaptureError('pending physical binding count exceeds its bound')
    ordered(inventories,lambda value:value['inventory'])
    for binding in inventories:
        fields(binding,('inventory','root'))
        absolute(binding['root'])
        value = objects.get(digest(binding['inventory']))
        if value is None or value.kind not in PHYSICAL:
            raise CaptureError('pending physical binding has no corresponding object')
    if len(inventories) != sum(value.kind in PHYSICAL for value in objects.values()):
        raise CaptureError('pending bindings must cover every physical object')
    check_bytes = sum(measure(value,assembly.budget.limits.evidence)[0] for value in checks.values())
    if check_bytes > assembly.budget.limits.evidence:
        raise CaptureError('pending check evidence total exceeds its bound')
    for result in probes.results:
        result.require_success()


def _hash(data,budget):
    budget.hash(len(data))
    return hashlib.sha256(data).hexdigest()


def publish(assembly,row,checks,inventories,provenance,probes,destination,verify):
    """All inputs are admitted caller owners; publication adds bounded scratch."""
    budget,objects = assembly.budget,assembly.objects.values
    file_count = len(objects) + len(CHECKS) + 2*len(probes.results) + 1
    if file_count > 65_536 or probes.budget is not budget:
        raise CaptureError('pending pack requires bounded files and the shared probe owner')
    scratch = (64*1024 + 768*file_count + 16*MAX_PATH
               + 256*sum(len(p.arguments)+len(p.environment) for p in probes.results)
               + 256*sum(len(value.references) for value in objects.values()))
    # The small returned digest receipt transfers to the caller; everything else
    # introduced here is dropped inside _publish before this scratch settles.
    budget.record(1024)
    with budget.scratch(scratch):
        _validate(assembly,row,checks,inventories,provenance,probes)
        return _publish(assembly,row,checks,inventories,provenance,probes,destination,verify)


def _publish(assembly,row,checks,inventories,provenance,probes,destination,verify):
    budget,objects = assembly.budget,assembly.objects.values
    absolute(os.fspath(destination))
    selected = Path(destination)
    name = path(selected.name)
    before = budget.retained
    try:
        parent = Root(selected.parent,budget)
    except BaseException:
        budget.release(budget.retained-before)
        raise
    parent_charge = budget.retained-before
    output = None
    directories = {}
    try:
        verify()
        chain = encode(row.toolchain,budget)
        try:
            if _hash(chain.data,budget) != row.toolchain_digest:
                raise CaptureError('pending Toolchain changed before publication')
        finally:
            charge=chain.charge;del chain;budget.release(charge)
        parent.verify_root()
        os.mkdir(name,dir_fd=parent.fd)
        output=os.open(name,DIR_FLAGS,dir_fd=parent.fd)
        for part in ('objects','checks','probes'):
            os.mkdir(part,dir_fd=output)
            directories[part]=os.open(part,DIR_FLAGS,dir_fd=output)
        written=[]
        index=[]
        for identity,value in sorted(objects.items()):
            written.append(('objects',identity,_write(directories['objects'],identity,value.data)))
            index.append({'digest':identity,'kind':value.kind,'length':len(value.data),
                          'references':[{'kind':kind,'digest':digest} for kind,digest in value.references]})
        checked=[]
        for key in sorted(CHECKS):
            encoded=encode(checks[key],budget,budget.limits.evidence)
            try:
                filename=key+'.json'
                written.append(('checks',filename,_write(directories['checks'],filename,encoded.data)))
                checked.append({'key':key,'file':'checks/'+filename,'digest':_hash(encoded.data,budget),'length':len(encoded.data)})
            finally:
                charge=encoded.charge;del encoded;budget.release(charge)
        observations=[]
        for at,result in enumerate(probes.results):
            streams={}
            for stream,raw in (('stdout',result.stdout),('stderr',result.stderr)):
                filename=f'{at:05}.{stream}'
                written.append(('probes',filename,_write(directories['probes'],filename,raw)))
                streams[stream]={'file':'probes/'+filename,'digest':_hash(raw,budget),'length':len(raw)}
            observations.append({'arguments':list(result.arguments),'environment':dict(result.environment),
                                 'cwd':result.cwd,'exit_code':result.exit_code,'failure':result.failure,
                                 'elapsed_ms':result.elapsed_ms,**streams})
        pending={'schema':'rava.pending-host-qualification','version':1,'status':'pending-review',
                 'target':row.target,'profile':row.profile,'provenance':provenance,
                 'base':assembly.bases[row.target],
                 'row':{'target':row.target,'profile':row.profile,'toolchain':row.toolchain,
                        'toolchain_digest':row.toolchain_digest,'compiler_artifact':row.compiler_artifact},
                 'objects':index,'checks':checked,'inventories':inventories,'probes':observations}
        encoded=encode(pending,budget,budget.limits.evidence)
        try:
            pending_revision=_write(output,'pending.json',encoded.data)
            identity=_hash(encoded.data,budget)
            length=len(encoded.data)
        finally:
            charge=encoded.charge;del encoded;budget.release(charge)
        for part,filename,revision in written:
            _settle_file(directories[part],filename,revision)
        _settle_file(output,'pending.json',pending_revision)
        for part,descriptor in directories.items():
            _same_directory(output,part,descriptor)
        _same_directory(parent.fd,name,output)
        parent.verify_root()
        verify()
        return {'digest':identity,'length':length,'status':'pending-review'}
    finally:
        for descriptor in directories.values():
            os.close(descriptor)
        if output is not None:
            os.close(output)
        parent.close();del parent
        budget.release(parent_charge)
