"""Bridge canonical DataTree source values to the independent selector model."""
from __future__ import annotations
from dataclasses import dataclass
from typing import Any, Dict, Tuple
from functional_oracle import (ABSENT, ListValue, Ordinal, PairValue, RecordValue,
    VariantValue, OracleError, OracleLimit, perfect, imperfect, present)
from narrative_selector_model import (TreeNode, Selector, SelectorError,
    compile_selector, locate, select_one, replace_one)


@dataclass(frozen=True)
class ValidatedTreeValue:
    value: RecordValue
    schema_name: str
    schema_version: str


PRIMITIVES = {
    'compile selector': ('source',), 'select nodes': ('in','using'),
    'select one': ('in','using'), 'replace one': ('in','using','with'),
    'decode node': ('as','from'), 'validate tree': ('value','against'),
}


def register(reader):
    reader.records.update({
        'DataTree':('root',), 'Codec':('decode',),
        'TreeSchema':('name','version','check'),
        'SchemaDiagnostic':('location','expected','actual'),
        'SelectorError':('offset','explanation'),
        'SelectionAmbiguity':('count','locations'),
    })
    for owner,names in [
        ('DataNode',[('NullNode',False),('BoolNode',True),('NumberNode',True),
                     ('StringNode',True),('ListNode',True),('ObjectNode',True)]),
        ('SelectorIssue',[('Invalid',True)]),
        ('SelectionIssue',[('Missing',False),('Ambiguous',True)]),
        ('SchemaIssue',[('Mismatch',True)]),
    ]:
        for name,payload in names:
            reader.cases[owner+'.'+name]=(owner,name,payload)


def to_model(root:VariantValue,budget:int=100000)->TreeNode:
    from narrative_oracle import DictionaryValue,FiniteDecimal
    completed={};tasks=[(root,False)];steps=0
    while tasks:
        value,expanded=tasks.pop();steps+=1
        if steps>budget:raise OracleLimit('tree conversion work limit')
        if id(value) in completed:continue
        if not isinstance(value,VariantValue) or value.owner!='DataNode':raise OracleError('expected DataNode')
        kind=value.case
        if kind=='NullNode':result=TreeNode.scalar(None)
        elif kind in {'BoolNode','StringNode'}:result=TreeNode.scalar(value.payload)
        elif kind=='NumberNode':
            if not isinstance(value.payload,FiniteDecimal):raise OracleError('number node requires finite decimal')
            result=TreeNode.scalar(value.payload.value)
        elif kind in {'ListNode','ObjectNode'}:
            payload=value.payload
            if kind=='ListNode':
                if not isinstance(payload,ListValue):raise OracleError('ListNode requires List')
                children=list(payload.items())
            else:
                if not isinstance(payload,DictionaryValue):raise OracleError('ObjectNode requires Dictionary')
                children=[pair.right for pair in payload.entries]
            if not expanded:
                tasks.append((value,True));tasks.extend((child,False) for child in reversed(children));continue
            if kind=='ListNode':result=TreeNode.sequence(*(completed[id(child)] for child in children))
            else:result=TreeNode.object(*[(pair.left,completed[id(pair.right)]) for pair in payload.entries])
        else:raise OracleError('unknown DataNode case '+kind)
        completed[id(value)]=result
    return completed[id(root)]


def from_model(root:TreeNode,budget:int=100000)->VariantValue:
    from narrative_oracle import DictionaryValue,FiniteDecimal
    completed={};tasks=[(root,False)];steps=0
    while tasks:
        value,expanded=tasks.pop();steps+=1
        if steps>budget:raise OracleLimit('tree conversion work limit')
        if id(value) in completed:continue
        kind=value.kind
        if kind=='null':result=VariantValue('DataNode','NullNode')
        elif kind in {'bool','string'}:result=VariantValue('DataNode','BoolNode' if kind=='bool' else 'StringNode',value.value,True)
        elif kind=='number':result=VariantValue('DataNode','NumberNode',FiniteDecimal(value.value),True)
        elif kind in {'list','object'}:
            children=list(value.value) if kind=='list' else [child for _,child in value.value]
            if not expanded:
                tasks.append((value,True));tasks.extend((child,False) for child in reversed(children));continue
            if kind=='list':payload=ListValue(tuple(completed[id(child)] for child in children))
            else:payload=DictionaryValue(tuple(PairValue(key,completed[id(child)]) for key,child in value.value))
            result=VariantValue('DataNode','ListNode' if kind=='list' else 'ObjectNode',payload,True)
        else:raise OracleError('unknown model node')
        completed[id(value)]=result
    return completed[id(root)]


def safe_location(root:TreeNode,path:Tuple[Any,...])->str:
    result=[];node=root
    for part in path:
        if type(part) is int:
            result.append(str(part));node=node.value[part]
        else:
            keys=sorted(key for key,_ in node.value);result.append(str(keys.index(part)))
            node=next(value for key,value in node.value if key==part)
    return '$'+''.join('['+part+']' for part in result)


def ambiguity(root,selected):
    details=RecordValue('SelectionAmbiguity',(
        ('count',Ordinal('Nat',len(selected.matches))),
        ('locations',ListValue(tuple(safe_location(root,item.path) for item in selected.matches))),
    ))
    return imperfect(VariantValue('SelectionIssue','Ambiguous',details,True))


def primitive(machine,name:str,arguments:Dict[str,Any]):
    from narrative_oracle import TextValue
    if name not in {'compile selector','select nodes','select one','replace one'}:return NotImplemented
    if set(arguments)!=set(PRIMITIVES[name]):raise OracleError('primitive labels for '+name)
    if name=='compile selector':
        try:return perfect(compile_selector(arguments['source']))
        except SelectorError as error:
            issue=RecordValue('SelectorError',(('offset',Ordinal('Nat',error.offset)),('explanation',TextValue(str(error)))))
            return imperfect(VariantValue('SelectorIssue','Invalid',issue,True))
    tree=arguments['in'];selector=arguments['using']
    if not isinstance(tree,RecordValue) or tree.owner!='DataTree':raise OracleError('selector requires DataTree')
    if not isinstance(selector,Selector):raise OracleError('compiled Selector required')
    root=to_model(machine.project(tree,'root'),machine.item_limit)
    if name=='select nodes':
        return machine.bounded(from_model(item.node) for item in locate(root,selector,budget=machine.item_limit))
    if name=='select one':
        result=select_one(root,selector,budget=machine.item_limit)
        if result.kind=='ambiguous':return ambiguity(root,result)
        return perfect(ABSENT if result.kind=='absent' else present(from_model(result.node)))
    result=replace_one(root,selector,to_model(arguments['with']),budget=machine.item_limit)
    if result.kind=='ambiguous':return ambiguity(root,result)
    if result.kind=='missing':return imperfect(VariantValue('SelectionIssue','Missing'))
    return perfect(RecordValue('DataTree',(('root',from_model(result.node)),)))


def dispatch(machine,name,arguments)->bool:
    if name=='decode node':
        if set(arguments)!={'as','from'}:raise OracleError('decode labels')
        machine.invoke(machine.project(arguments['as'],'decode'),{'node':arguments['from']},False)
        return True
    if name=='validate tree':
        if set(arguments)!={'value','against'}:raise OracleError('validate tree labels')
        schema=arguments['against'];tree=arguments['value']
        machine.tasks.append(('m03-tree-validation-done',tree,machine.project(schema,'name'),machine.project(schema,'version')))
        machine.invoke(machine.project(schema,'check'),{'tree':tree},False)
        return True
    return False


def extension(machine,frame)->bool:
    if frame[0]!='m03-tree-validation-done':return False
    result=machine.values.pop()
    if not isinstance(result,VariantValue) or result.owner!='Outcome':raise OracleError('schema check requires Outcome')
    if result.case=='imperfect':machine.values.append(result)
    else:machine.values.append(perfect(ValidatedTreeValue(frame[1],frame[2],frame[3])))
    return True
