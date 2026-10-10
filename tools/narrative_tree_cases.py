"""Dynamic-tree source fixtures using the recorded M03 public interfaces."""
from __future__ import annotations
from typing import List
from control_qualification import function, match
from functional_oracle import quote_string
from narrative_cases import Cases, query
from native_qualification import SourceCase


def string_node(text:str)->str:return 'DataNode.StringNode with '+quote_string(text)
def object_node(entries)->str:
    return 'DataNode.ObjectNode with (a dictionary of String to DataNode with {'+', '.join(quote_string(key)+': ('+value+')' for key,value in entries)+'})'
def list_node(values)->str:return 'DataNode.ListNode with ['+', '.join(values)+']'
def tree(root)->str:return 'DataTree { root: '+root+' }'
def tree_fixture()->str:
    users=list_node([object_node([('name',string_node('Lina')),('active','DataNode.BoolNode with true')]),object_node([('name',string_node('Ada')),('active','DataNode.BoolNode with false')])])
    return tree(object_node([('users',users),('metadata',object_node([('status',string_node('ready'))]))]))


def with_selector(source:str,body:str,typ:str='Int',fallback:str='0')->str:
    expression=match('call compile selector(source: '+quote_string(source)+')',[
        ('is perfect with selector',body),
        ('is imperfect with issue','yield '+fallback),
    ])
    return function('let input be '+tree_fixture()+'\nreturn '+expression,typ)


def as_string(node:str)->str:
    return match(node,[('is DataNode.StringNode with value','yield value'),('otherwise','yield "other"')])


def one_string(selector:str)->str:
    selected=match('call select one(in: input, using: selector)',[
        ('is perfect with maybe', 'yield '+match('maybe',[
            ('is present with node','yield '+as_string('node')),
            ('is absent','yield "absent"'),
        ])),
        ('is imperfect with issue','yield "ambiguous"'),
    ])
    return with_selector(selector,'yield '+selected,'String','"invalid"')


def dynamic_tree_cases()->List[SourceCase]:
    c=Cases()
    for label,path,expected in [
        ('first','users[0] > name','Lina'),('second','users[1] > name','Ada'),
        ('missing','users[9] > name','absent'),('direct','name','absent'),
        ('wrong_case','Users[0] > name','absent'),('nested','metadata > status','ready'),
        ('ambiguous','users > * > name','ambiguous'),
        ('leading_zero','users[0001] > name','Ada'),
        ('huge_index','users['+'9'*200+'] > name','absent'),
    ]:c.good('selector_one_'+label,one_string(path),expected+'\n',('R046',))
    c.good('selector_all_list_order',function('return '+as_string('node'),'String','node string','node of DataNode')+with_selector('users > * > name','let nodes be call select nodes(in: input, using: selector)\nyield '+query('nodes','node','then transform each to call node string(node: node) as text'),'List of String','[]'),'["Lina", "Ada"]\n',('R046',))
    for name,path,expected in [('single','metadata',1),('multiple','users > *',2),('none','missing',0),('scalars','users[0] > active > *',0)]:
        c.good('selector_nodes_'+name,with_selector(path,'yield call size(of: call select nodes(in: input, using: selector))','Nat','call size(of: [1])'),str(expected)+'\n',('R046',))
    for label,path,offset in [('empty','',0),('leading_digit','1users',0),('negative_index','users[-1]',6),('empty_index','users[]',6),('missing_bracket','users[1',7),('trailing_separator','users > ',8),('dot','users.name',5),('wildcard_index','*[0]',1),('unicode','á',0)]:
        body=match('call compile selector(source: '+quote_string(path)+')',[
            ('is perfect with selector','yield call size(of: [1,2,3])'),
            ('is imperfect with reason','yield '+match('reason',[('is SelectorIssue.Invalid with detail','yield detail.offset')]))
        ])
        c.good('selector_invalid_'+label,function('return '+body,'Nat'),str(offset)+'\n',('R046',))
    ambiguity=match('call select one(in: input, using: selector)',[
        ('is perfect with value','yield call size(of: [])'),
        ('is imperfect with reason','yield '+match('reason',[
            ('is SelectionIssue.Missing','yield call size(of: [1])'),
            ('is SelectionIssue.Ambiguous with detail','yield detail.count')]))
    ])
    ambiguity=ambiguity.replace('call size(of: [])','call size(of: [1])')
    c.good('selector_ambiguity_counts_each_location',with_selector('users > *','yield '+ambiguity,'Nat','call size(of: [1])'),'2\n',('R046',))
    locations=ambiguity.replace('yield detail.count','yield call size(of: detail.locations)')
    c.good('selector_ambiguity_has_safe_locations',with_selector('users > *','yield '+locations,'Nat','call size(of: [1])'),'2\n',('R046',))
    shared=function('let leaf be '+string_node('same')+'\nlet input be '+tree(list_node(['leaf','leaf']))+'\nreturn '+match('call compile selector(source: "*")',[
        ('is perfect with selector','yield '+ambiguity),('is imperfect with reason','yield call size(of: [1])')]),'Nat')
    c.good('selector_shared_value_is_still_two_matches',shared,'2\n',('R046',))
    success=match('call replace one(in: input, using: selector, with: '+string_node('Updated')+')',[
        ('is perfect with changed','let first be call select one(in: input, using: selector)\nlet second be call select one(in: changed, using: selector)\nyield first is second'),
        ('is imperfect with issue','yield true'),
    ])
    c.good('selector_replacement_keeps_original',with_selector('users[0] > name','yield '+success,'Bool','true'),'false\n',('R046',))
    for label,path,expected in [('missing','missing','true\n'),('ambiguous','users > *','false\n')]:
        result=match('call replace one(in: input, using: selector, with: DataNode.NullNode)',[
            ('is perfect with changed','yield false'),
            ('is imperfect with issue','yield '+match('issue',[
                ('is SelectionIssue.Missing','yield true'),('is SelectionIssue.Ambiguous with detail','yield false')]))
        ])
        c.good('selector_replacement_'+label,with_selector(path,'yield '+result,'Bool','false'),expected,('R046',))
    # Codecs exercise ordinary typed user-supplied decoder closures.
    decoder=function('return '+match('node',[
        ('is DataNode.StringNode with value','yield perfect with value'),
        ('otherwise','yield imperfect with SchemaIssue.Mismatch with SchemaDiagnostic { location: "$", expected: "String", actual: "other" }'),
    ]),'Outcome of String because SchemaIssue','decode string','node of DataNode')
    for label,node,expected in [('string',string_node('decoded'),'decoded'),('wrong','DataNode.NullNode','String')]:
        decode=match('call decode node(as: codec, from: '+node+')',[
            ('is perfect with value','yield value'),
            ('is imperfect with reason','yield '+match('reason',[('is SchemaIssue.Mismatch with detail','yield detail.expected')]))
        ])
        c.good('codec_'+label,decoder+function('let codec be Codec { decode: function decode string }\nreturn '+decode,'String'),expected+'\n',('R046',))
    checker=function('return perfect with ()','Outcome of Unit because SchemaIssue','accept tree','tree of DataTree')
    validate=match('call validate tree(value: input, against: schema)',[
        ('is perfect with checked','yield (checked.schema_name, checked.schema_version)'),
        ('is imperfect with reason','yield ("invalid", "0")'),
    ])
    c.good('tree_validation_records_schema_identity',checker+function('let input be '+tree_fixture()+'\nlet schema be TreeSchema { name: "users", version: "1", check: function accept tree }\nreturn '+validate,'Pair of String and String'),'("users", "1")\n',('R046',))
    rejected=function('return imperfect with SchemaIssue.Mismatch with SchemaDiagnostic { location: "$", expected: "Object", actual: "Null" }','Outcome of Unit because SchemaIssue','reject tree','tree of DataTree')
    result=match('call validate tree(value: input, against: schema)',[
        ('is perfect with checked','yield "unexpected"'),
        ('is imperfect with reason','yield '+match('reason',[('is SchemaIssue.Mismatch with detail','yield detail.actual')]))
    ])
    c.good('tree_validation_keeps_schema_failure',rejected+function('let input be '+tree('DataNode.NullNode')+'\nlet schema be TreeSchema { name: "users", version: "1", check: function reject tree }\nreturn '+result,'String'),'Null\n',('R046',))
    finite=match('call finite decimal(value: 0.3)',[
        ('is perfect with value','yield value.value'),('is imperfect with issue','yield 0.0'),
    ])
    c.good('tree_finite_decimal_exact',function('return '+finite,'Number'),'3/10\n',('R046',))
    nonfinite='let rational be '+match('1/3',[('is perfect with value','yield value'),('is imperfect with issue','yield 0.0')])+'\nreturn '+match('call finite decimal(value: rational)',[
        ('is perfect with value','yield false'),('is imperfect with issue','yield issue is JsonIssue.NonTerminatingNumber')])
    c.good('tree_nonterminating_decimal_rejected',function(nonfinite,'Bool'),'true\n',('R046',))
    c.bad('selector_constructor_is_opaque',function('return Selector { steps: [] }','Selector'))
    c.bad('selector_source_requires_string',function('return call compile selector(source: 42)','Outcome of Selector because SelectorIssue'))
    c.bad('selector_selection_requires_tree',function('let selector be '+match('call compile selector(source:"*")',[('is perfect with value','yield value'),('is imperfect with issue','return []')])+'\nreturn call select nodes(in: 42, using: selector)','List of DataNode'))
    c.bad('data_node_requires_typed_payload',function('return DataNode.StringNode with 42','DataNode'))
    c.bad('data_number_requires_finite_decimal',function('return DataNode.NumberNode with 0.3','DataNode'))
    c.bad('finite_decimal_constructor_is_opaque',function('return FiniteDecimal { value: 0.3 }','FiniteDecimal'))
    c.bad('validated_tree_constructor_is_opaque',function('return ValidatedTree { value: DataTree { root: DataNode.NullNode }, schema_name: "x", schema_version: "1" }','ValidatedTree'))
    c.bad('codec_decoder_result_matches_generic_type',decoder+function('let codec as Codec of (Int) be Codec { decode: function decode string }\nreturn 42'))
    effect=decoder.replace('ret Outcome of String because SchemaIssue =','ret Outcome of String because SchemaIssue requires [Console] =')
    c.bad('codec_decoder_is_pure',effect+function('let codec be Codec { decode: function decode string }\nreturn 42'),'E_EFFECT')
    c.bad('tree_schema_checker_returns_unit',function('return perfect with 42','Outcome of Int because SchemaIssue','check','tree of DataTree')+function('let schema be TreeSchema { name: "x", version: "1", check: function check }\nreturn 42'))
    return c.cases
