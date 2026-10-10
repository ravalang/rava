"""Join settled platform closures to role inventories and pending catalog rows."""
from dataclasses import dataclass
import hashlib

from .bounds import CaptureError
from .catalog_assembly import Assembly, Data
from .catalog_objects import encode
from .catalog_publication import absolute
from .qualification_evidence import outcomes


@dataclass(frozen=True)
class Roles:
    captured: object
    data: dict
    prerequisites: list
    grouped_names: tuple


@dataclass(frozen=True)
class Pending:
    assembly: object
    row: object
    checks: dict
    inventories: list
    roles: Roles
    binding_index: dict


def _supplement(data, prerequisites, key, kind, names, supplied):
    if not names:
        return
    names=sorted(set(names))
    for name in names:
        absolute(name)
    data[key]=Data(supplied.root,{**supplied.record,'role':kind,'searches':[]})
    prerequisites.append({'key':key,'kind':kind,'names':names,'version':None,'inventory':key})


def _loader(prerequisites, key, names):
    if names:
        names=sorted(set(names))
        for name in names:
            absolute(name)
        prerequisites.append({'key':key,'kind':'loader','names':names,'version':None,'inventory':'loader'})


def role_records(qualification):
    """Supplemental roles borrow full file/alias tables from their supplying root."""
    q=qualification;budget=q.budget;target=q.inputs.base['target']
    if not q.settled:
        raise CaptureError('catalog composition requires settled native stages')
    if target=='aarch64-apple-darwin':
        count=sum(len(item.dependencies.provided)+len(item.dependencies.reexported) for item in q.stubs.files)
        count+=sum(map(len,q.prerequisite_names))
        amount=16*1024+256*count
    elif target=='aarch64-unknown-linux-gnu':
        count=sum(len(closure.files) for closure in q.closures)
        amount=16*1024+384*count+12*sum(len(node.root.canonical)+len(node.path)
                                              for closure in q.closures for node in closure.files)
    else:
        raise CaptureError('catalog composition target is unsupported')
    if count>65_536:
        raise CaptureError('catalog prerequisite name count exceeds its bound')
    # Set/list overlap, prerequisite records, Data wrappers and Linux absolute
    # names are admitted before construction; captured rows remain borrowed.
    budget.record(amount)
    sysroot=Data(q.sdk,q.sdk.record(target,'sysroot'))
    data={'sysroot':sysroot,'resource':Data(q.resource,q.resource.record(target,'resource')),
          'loader':Data(q.tool,q.namespace)}
    prerequisites=[]
    if target=='aarch64-apple-darwin':
        libraries=[];frameworks=[]
        for item in q.stubs.files:
            for _,name in (*item.dependencies.provided,*item.dependencies.reexported):
                (frameworks if '.framework/' in name else libraries).append(name)
        _supplement(data,prerequisites,'sdk-libraries','library',libraries,sysroot)
        _supplement(data,prerequisites,'sdk-frameworks','framework',frameworks,sysroot)
        _loader(prerequisites,'loader',q.prerequisite_names[0])
        _loader(prerequisites,'loader-absence',q.prerequisite_names[1])
        captured=q.closure.stages[0].captured
    else:
        libraries=[];startup=[];loader=[]
        for closure in q.closures:
            for node in closure.files:
                if node.root is q.sdk:
                    selected=startup if node.kind=='elf' and node.elf.kind=='REL' else libraries
                    selected.append(node.root.canonical.rstrip('/')+'/'+node.path)
                elif (node.root is q.tool and node.kind=='elf' and node.elf.kind=='DYN'
                      and node.elf.interpreter is None):
                    loader.append(node.root.canonical.rstrip('/')+'/'+node.path)
        loader.append(q.tool.canonical.rstrip('/')+'/'+q.entries['loader'])
        _supplement(data,prerequisites,'system-libraries','library',libraries,sysroot)
        _supplement(data,prerequisites,'startup','startup',startup,sysroot)
        _loader(prerequisites,'loader',loader)
        captured=q.captures[0]
    prerequisites.sort(key=lambda value:value['key'])
    grouped_names=(libraries,frameworks) if target=='aarch64-apple-darwin' else (libraries,startup,loader)
    return Roles(captured,data,prerequisites,grouped_names)


def _bindings(assembly,row,data,qualification):
    budget=assembly.budget
    budget.reserve(8192+1024*len(data))
    roots={identity:qualification.inputs.release.canonical
           for identity in qualification.inputs.base['artifacts'].values()}
    roots[row.toolchain['native_tools'][0]['digest']]=qualification.tool.canonical
    for supplied in data.values():
        encoded=encode(supplied.record,budget)
        try:
            budget.hash(len(encoded.data))
            identity=hashlib.sha256(encoded.data).hexdigest()
            original=assembly.objects.values.get(identity)
            if original is None or original.kind!='tool-data' or original.data!=encoded.data:
                raise CaptureError('physical binding differs from emitted native data')
            previous=roots.get(identity)
            if previous is not None and previous!=supplied.root.canonical:
                raise CaptureError('one inventory has conflicting physical roots')
            roots[identity]=supplied.root.canonical
        finally:
            charge=encoded.charge;del encoded;budget.release(charge)
    return ([{'inventory':identity,'root':root} for identity,root in sorted(roots.items())],roots)


def compose(qualification,loaded,facts,regressions,provenance):
    q=qualification
    if q.inputs.base is not loaded.base or q.budget is not loaded.budget:
        raise CaptureError('catalog composition requires its exact loaded inputs and ledger')
    q._verify();loaded.verify()
    assembly=Assembly(q.budget)
    assembly.base(loaded.base,loaded.all_records())
    roles=role_records(q)
    row=assembly.captured_row(roles.captured,roles.data,facts,roles.prerequisites)
    checks=outcomes(row,q,regressions,provenance)
    inventories,binding_index=_bindings(assembly,row,roles.data,q)
    loaded.base_root.verify(True)
    q._verify();loaded.verify()
    q.budget.record(256)
    return Pending(assembly,row,checks,inventories,roles,binding_index)
