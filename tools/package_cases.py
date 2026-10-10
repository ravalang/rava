"""Canonical multi-file M04 programs and manifest failure cases."""
from __future__ import annotations
from dataclasses import dataclass, field, replace
import json
import random
from typing import Dict, List, Mapping, Optional, Sequence, Tuple
from control_qualification import function, match

PROFILE = 'm04-packages'
RULES = ('R013','R014','R016','R017','R035','R065','R066','R071','R072')


def manifest(modules: Mapping[str,str], *, project: Optional[Mapping[str,object]]=None,
             grants: str='[grants]\n', extra: str='') -> str:
    metadata={'name':'package-acceptance','language':'0.0.1','unicode':'16.0.0','markdown':'commonmark-0.31.2-safe'}
    if project is not None: metadata.update(project)
    text='[project]\n'+''.join(key+' = '+json.dumps(value,ensure_ascii=False)+'\n' for key,value in metadata.items())
    return text+'\n'+grants+'\n[modules]\n'+''.join(json.dumps(name)+' = '+json.dumps(path,ensure_ascii=False)+'\n' for name,path in modules.items())+'\n'+extra


@dataclass(frozen=True)
class PackageCase:
    name: str
    files: Mapping[str,str]
    manifest_path: str='rava.toml'
    entry: Optional[str]=None
    output: Optional[str]=None
    diagnostic: Optional[str]=None
    phase: str='check'
    diagnostic_file: Optional[str]=None
    diagnostic_token: Optional[str]=None
    status: int=1
    syntax_valid: bool=True
    symlinks: Tuple[Tuple[str,str],...]=()
    hardlinks: Tuple[Tuple[str,str],...]=()
    directories: Tuple[str,...]=()
    external_files: Mapping[str,str]=field(default_factory=dict)
    rules: Tuple[str,...]=RULES


def package(name: str, sources: Mapping[str,str], *, output: Optional[str]=None,
            entry: Optional[str]=None, diagnostic: Optional[str]=None,
            paths: Optional[Mapping[str,str]]=None, **kwargs: object) -> PackageCase:
    mapping=dict(paths or {domain:domain.replace('.','/')+'.rava' for domain in sources})
    files={mapping[domain]:source for domain,source in sources.items()}
    files['rava.toml']=manifest(mapping)
    return PackageCase(name,files,output=output,entry=entry,diagnostic=diagnostic,**kwargs)


def domain(name: str, declarations: str, imports: str='') -> str:
    return 'domain '+name+'\n'+imports+'\n'+declarations


def two(name: str, declarations: str, body: str='return call Lib.answer()', result: str='Int',
        *, output: Optional[str]='42\n', diagnostic: Optional[str]=None, **kwargs: object) -> PackageCase:
    return package(name,{'Application':domain('Application',function(body,result),'import Library as Lib\n'),
                         'Library':domain('Library',declarations)},output=None if diagnostic else output,diagnostic=diagnostic,**kwargs)


def canonical_cases() -> List[PackageCase]:
    cases=[]
    cases.append(package('canonical_library_module_pair',{
        'Application':'domain Application\nimport Domain.Models as Models\n\ndef describe(for item of Models.Item) ret String =\n  return item\'s name\n',
        'Domain.Models':'domain Domain.Models\n\npublic type Item has\n  name of String\n\npublic def item() ret Item =\n  return Item { name: "Rava" }\n',
    }))
    cases.append(package('canonical_module_pair_executable',{
        'Application':'domain Application\nimport Domain.Models as Models\n\ndef describe(for item of Models.Item) ret String =\n  return item\'s name\n\ndef main() ret String =\n  return call describe(for: call Models.item())\n',
        'Domain.Models':'domain Domain.Models\n\npublic type Item has\n  name of String\n\npublic def item() ret Item =\n  return Item { name: "Rava" }\n',
    },output='Rava\n'))
    return cases


def module_cases() -> List[PackageCase]:
    c=canonical_cases()
    answer='public '+function('return 42',name='answer')
    c.append(two('import_public_function',answer))
    c.append(two('private_helper_reached_through_public_function',function('return 40',name='helper')+'public '+function('return call helper()+2',name='answer')))
    c.append(two('qualified_call_ignores_local_same_spelling',answer,'let answer be 0\nreturn call Lib.answer()+answer'))
    c.append(two('multiword_imported_function','public '+function('return value+2',name='increase by two',parameters='value of Int'),'return call Lib.increase by two(value: 40)'))
    c.append(two('escaped_imported_function','public '+function('return value',name='first or zero',parameters='value of Int'),'let callback be function Lib.`first or zero`\nreturn call callback(value: 42)'))
    c.append(two('function_reference_import','public '+function('return value+2',name='increase',parameters='value of Int'),'let callback be function Lib.increase\nreturn call callback(value: 40)'))
    c.append(two('qualified_record_constructor','public type Item has\n  value of Int\n','let item be Lib.Item { value: 42 }\nreturn item.value'))
    c.append(two('qualified_record_signature','public type Item has\n  value of Int\npublic '+function('return item.value',name='value',parameters='item of Item'),'return call Lib.value(item: Lib.Item { value: 42 })'))
    generic='public def identity with any Item(value of Item) ret Item =\n  return value\n'
    c.append(two('imported_generic_function_int',generic,'return call Lib.identity(value: 42)'))
    c.append(two('imported_generic_function_number',generic,'return call Lib.identity(value: 0.1+0.2)','Number',output='3/10\n'))
    c.append(two('imported_generic_function_string',generic,'return call Lib.identity(value: "Luanda")','String',output='Luanda\n'))
    box='public type Box with any Item has\n  value of Item\npublic def wrap with any Item(value of Item) ret Box of (Item) =\n  return Box { value: value }\n'
    c.append(two('imported_generic_record',box,'let wrapped as Lib.Box of (Int) be call Lib.wrap(value: 42)\nreturn wrapped.value'))
    c.append(two('imported_generic_record_direct',box,'let wrapped as Lib.Box of (Int) be Lib.Box { value: 42 }\nreturn wrapped.value'))
    tree='public type Tree with any Item is either\n  Leaf with Item\n  or Empty\n'
    c.append(two('imported_generic_variant',tree,'let tree as Lib.Tree of (Int) be Lib.Tree.Leaf with 42\nreturn '+match('tree',[('is Lib.Tree.Leaf with item','yield item'),('is Lib.Tree.Empty','yield 0')])) )
    c.append(two('public_alias_preserves_nominal_identity','public type Item has\n  value of Int\npublic alias Existing to Item\n','let item as Lib.Existing be Lib.Item { value: 42 }\nreturn item.value'))
    c.append(two('alias_to_scalar','public alias Count to Int\n','let value as Lib.Count be 42\nreturn value'))
    status='public type Status is either\n  Ready\n  or Missing\n'
    c.append(two('qualified_nullary_variant',status,'return '+match('Lib.Status.Ready',[('is Lib.Status.Ready','yield 42'),('is Lib.Status.Missing','yield 0')])) )
    issue='public type Issue is either\n  Missing\n  or Invalid with Int\npublic def find() ret Outcome of Int because Issue =\n  return imperfect with Issue.Missing\n'
    c.append(two('imported_outcome_reason',issue,'return '+match('call Lib.find()', [('is perfect with value','yield value'),('is imperfect with reason','yield '+match('reason',[('is Lib.Issue.Missing','yield 42'),('is Lib.Issue.Invalid with value','yield value')]))])))
    c.append(two('public_function_uses_private_type', 'type Secret has\n  number of Int\npublic '+function('let value be Secret { number: 42 }\nreturn value.number',name='answer')))
    plus='public '+function('return left+right',name='combine',parameters='left of Int, right of Int')
    c.append(two('imported_argument_labels_reordered',plus,'return call Lib.combine(right: 2, left: 40)'))
    c.append(two('imported_callback_in_query',generic,'return from [40,41] as value\n  then transform each to call Lib.identity(value: value)+1 as answer','List of Int',output='[41, 42]\n'))
    make='public '+function('return function(value of Int) ret Int =\n  return value+increment','Function (value of Int) ret (Int) requires []','make adder','increment of Int')
    c.append(two('returned_imported_closure_captures',make,'let add be call Lib.make adder(increment: 2)\nreturn call add(value: 40)'))
    cross={
        'Left':domain('Left','type Local has\n  value of Int\n'+function('return 20',name='helper')+'public '+function('return Local { value: call helper() }.value',name='value')),
        'Right':domain('Right','type Local has\n  value of Int\n'+function('return 22',name='helper')+'public '+function('return Local { value: call helper() }.value',name='value')),
        'Application':domain('Application',function('return call L.value()+call R.value()'),'import Left as L\nimport Right as R\n')}
    c.append(package('same_private_names_owned_by_distinct_modules',cross,output='42\n'))
    shared={
        'Base':domain('Base','public type Item has\n  value of Int\npublic '+function('return Item { value: 42 }','Item','item')),
        'Middle':domain('Middle','public alias Item to B.Item\npublic '+function('return call B.item()','Item','item'),'import Base as B\n'),
        'Application':domain('Application',function('let item as B.Item be call M.item()\nreturn item.value'),'import Base as B\nimport Middle as M\n')}
    c.append(package('type_identity_survives_reexported_alias',shared,output='42\n'))
    c.append(package('manifest_mapping_order_independent',dict(reversed(list(cross.items()))),output='42\n'))
    c.append(package('nested_module_paths_and_unicode_directory',{'Domain.Models':domain('Domain.Models',answer),'Application':domain('Application',function('return call Models.answer()'),'import Domain.Models as Models\n')},paths={'Domain.Models':'fonte ação/model.rava','Application':'fonte ação/main.rava'},output='42\n'))
    c.append(two('record_type_is_module_nominal','public type Value has\n  number of Int\npublic '+function('return value.number',name='read',parameters='value of Value'),'let value be Value { number: 42 }\nreturn call Lib.read(value: value)',diagnostic='E_TYPE'))
    # Add the local type to make the nominal mismatch independent of name lookup.
    last=c[-1];fs=dict(last.files);fs['Application.rava']=fs['Application.rava'].replace('\ndef main','\ntype Value has\n  number of Int\n\ndef main');c[-1]=replace(last,files=fs)
    for kind,declarations,body,result in [
        ('function',function('return 42',name='secret'),'return call Lib.secret()','Int'),
        ('function_reference',function('return 42',name='secret'),'let f be function Lib.secret\nreturn call f()','Int'),
        ('record','type Secret has\n  value of Int\n','let item be Lib.Secret { value: 42 }\nreturn item.value','Int'),
        ('alias','alias Hidden to Int\n','let value as Lib.Hidden be 42\nreturn value','Int'),
        ('rule','rule positive for Int =\n  it>0\n','return 42 satisfies Lib.positive','Bool'),
        ('constant','let hidden be 42\n','return Lib.hidden','Int'),
    ]:c.append(two('private_'+kind+'_access',declarations,body,result,diagnostic='E_SCOPE' if kind=='constant' else 'E_PRIVATE'))
    c.append(two('private_constant_call_access','let hidden be function() ret Int =\n  return 42\n','return call Lib.hidden()',diagnostic='E_PRIVATE'))
    c.append(two('unknown_imported_function',answer,'return call Lib.missing()',diagnostic='E_SCOPE'))
    c.append(two('unknown_imported_type',answer,'let value as Lib.Missing be 42\nreturn value',diagnostic='E_SCOPE'))
    c.append(two('wrong_imported_function_label',plus,'return call Lib.combine(left: 40, extra: 2)',diagnostic='E_LABEL'))
    c.append(two('imported_case_requires_owning_type',status,'return '+match('Lib.Ready',[('is anything','yield 42')]),diagnostic='E_SCOPE'))
    c.append(two('library_private_type_diagnostic',function('return true',name='hidden')+answer,diagnostic='E_TYPE',diagnostic_file='Library.rava',diagnostic_token='true'))
    for newline,label in [('\r\n','crlf'),('\r','cr')]:
        source='domain Library\n# café 😀\n'+function('return true',name='hidden')+answer
        bad=two('library_error_span_'+label,answer,diagnostic='E_TYPE',diagnostic_file='Library.rava',diagnostic_token='true');files=dict(bad.files);files['Library.rava']=source.replace('\n',newline);c.append(replace(bad,files=files))
    c.append(package('unreferenced_mapped_module_is_checked',{
        'Application':domain('Application',function('return 42')),
        'Broken':domain('Broken',function('return true',name='wrong'))},diagnostic='E_TYPE',diagnostic_file='Broken.rava',diagnostic_token='true'))
    for key in ['Left','Right']:
        source=domain(key,'public '+function('return 42',name='main'))
        if key=='Left':mains={'Left':source}
        else:mains[key]=source
    c.append(package('explicit_entry_among_multiple_main',mains,entry='Right.main',output='42\n'))
    c.append(package('ambiguous_default_entry',mains,diagnostic='E_ENTRY',phase='run',status=1))
    c.append(two('explicit_missing_entry',answer,entry='Application.missing',diagnostic='E_ENTRY',phase='run',status=1))
    c.append(two('library_only_check',answer))
    return c


def vocabulary_cases() -> List[PackageCase]:
    c=[]
    positive='public rule positive for Int =\n  it > 0\n'
    c.append(two('public_rule_direct',positive,'return 42 satisfies Lib.positive','Bool',output='true\n'))
    c.append(two('public_rule_checked_evidence',positive,'return '+match('42 must satisfy Lib.positive',[('is perfect with checked','yield checked.value'),('is imperfect with issue','yield 0')])))
    c.append(two('local_rule_keeps_imported_name_distinct',positive,'return (42 satisfies positive, 42 satisfies Lib.positive)','Pair of Bool and Bool',output='(false, true)\n'))
    old=c[-1];fs=dict(old.files);fs['Application.rava']=fs['Application.rava'].replace('\ndef main','\nrule positive for Int =\n  it < 0\n\ndef main');c[-1]=replace(old,files=fs)
    team='public type Team has\n  ids of List of Int\npublic '+function('return call unique values(in: team.ids)','Set of Int','administrator ids','for team of Team')
    declarations='noun team names Lib.Team\nmembers administrators of Lib.Team use Lib.administrator ids\nA valid team must have at least 3 administrators\n'
    for ids,result,name in [([],False,'empty'),([1,2],False,'two'),([1,2,3],True,'three'),([1,1,2],False,'duplicates')]:
        text='return Lib.Team { ids: '+str(ids)+' } satisfies valid team'
        p=two('imported_vocabulary_'+name,team,text,'Bool',output=str(result).lower()+'\n');fs=dict(p.files);fs['Application.rava']=fs['Application.rava'].replace('\ndef main','\n'+declarations+'\ndef main');c.append(replace(p,files=fs))
    exported=team+'public noun team names Team\npublic members administrators of Team use administrator ids\npublic A valid team must have at least 3 administrators\n'
    c.append(two('qualified_exported_sentence_rule',exported,'return Lib.Team { ids: [1,2,3] } satisfies Lib.valid team','Bool',output='true\n'))
    p=two('import_does_not_inject_vocabulary',exported,'return 42',diagnostic='E_VOCABULARY');fs=dict(p.files);fs['Application.rava']=fs['Application.rava'].replace('\ndef main','\nA another team must have at least 3 administrators\n\ndef main');c.append(replace(p,files=fs))
    badteam=team.replace('public def administrator ids','def administrator ids')
    p=two('local_vocabulary_cannot_use_private_selector',badteam,'return 42',diagnostic='E_PRIVATE');fs=dict(p.files);fs['Application.rava']=fs['Application.rava'].replace('\ndef main','\n'+declarations+'\ndef main');c.append(replace(p,files=fs))
    c.append(two('validated_imported_rule_type_annotation',positive,'let value as Outcome of (Validated of Int by Lib.positive) because RuleViolation of (Int) be 42 must satisfy Lib.positive\nreturn '+match('value',[('is perfect with checked','yield checked.value'),('is imperfect with issue','yield 0')])))
    return c


def constant_cases() -> List[PackageCase]:
    c=[]
    def case(name: str, declarations: str, body: str='return answer',diagnostic: Optional[str]=None,output: Optional[str]='42\n') -> None:
        c.append(package(name,{'Application':domain('Application',declarations+function(body))},diagnostic=diagnostic,output=None if diagnostic else output))
    case('constant_ordinary_value','let answer as Int be 42\n')
    case('constant_forward_dependency','let answer be base+2\nlet base be 40\n')
    case('constant_refers_to_later_function','let answer be call calculate()\n'+function('return 42',name='calculate'))
    case('constant_dependency_through_called_function','let answer be call calculate()\nlet base be 40\n'+function('return base+2',name='calculate'))
    case('constant_dependency_through_nested_calls','let answer be call outer()\n'+function('return call inner()',name='outer')+function('return base+2',name='inner')+'let base be 40\n')
    case('constant_lexical_shadowing','let answer be 99\n',body='let answer be 42\nreturn answer')
    case('constant_closure_capture','let offset be 2\nlet add be function(value of Int) ret Int =\n  return value+offset\n',body='return call add(value: 40)')
    case('constant_generic_function_use','let answer be call identity(value: 42)\ndef identity with any Item(value of Item) ret Item =\n  return value\n')
    for name,declaration in [('self','let answer be answer\n'),('pair','let answer be other\nlet other be answer\n'),('call','let answer be call read()\n'+function('return answer',name='read'))]:case('constant_cycle_'+name,declaration,diagnostic='E_INIT_CYCLE')
    case('constant_type_error','let answer as Int be true\n',diagnostic='E_TYPE')
    case('unused_constant_still_typechecked','let wrong as Int be true\n',body='return 42',diagnostic='E_TYPE')
    case('constant_effect_rejected','let answer be call effect()\n'+function('return 42',name='effect').replace('ret Int =','ret Int requires [Console] ='),diagnostic='E_EFFECT')
    case('constant_duplicate_name','let answer be 40\nlet answer be 42\n',diagnostic='E_SCOPE')
    case('constant_alias_cycle','alias First to Second\nalias Second to First\nlet answer as First be 42\n',diagnostic='E_TYPE')
    return c


def graph_cases() -> List[PackageCase]:
    c=[]
    c.append(package('import_missing_mapping',{'Application':domain('Application',function('return 42'),'import Unknown as U\n')},diagnostic='E_IMPORT'))
    c.append(package('import_cycle_two',{'One':domain('One',function('return 1'),'import Two as T\n'),'Two':domain('Two','public '+function('return 2',name='value'),'import One as O\n')},diagnostic='E_MODULE_CYCLE'))
    c.append(package('import_cycle_three',{'One':domain('One',function('return 1'),'import Two as T\n'),'Two':domain('Two','public '+function('return 2',name='value'),'import Three as T\n'),'Three':domain('Three','public '+function('return 3',name='value'),'import One as O\n')},diagnostic='E_MODULE_CYCLE'))
    c.append(package('import_self_cycle',{'Application':domain('Application',function('return 42'),'import Application as Myself\n')},diagnostic='E_MODULE_CYCLE'))
    answer='public '+function('return 42',name='answer')
    c.append(package('duplicate_import_alias',{'Application':domain('Application',function('return call L.answer()'),'import Left as L\nimport Right as L\n'),'Left':domain('Left',answer),'Right':domain('Right',answer)},diagnostic='E_IMPORT'))
    c.append(package('domain_mismatch',{'Application':domain('Different',function('return 42'))},diagnostic='E_MODULE_DOMAIN'))
    c.append(package('mapped_module_without_domain',{'Application':function('return 42')},diagnostic='E_MODULE_DOMAIN'))
    c.append(package('domain_appears_late',{'Application':function('return 42')+'domain Application\n'},diagnostic='E_PARSE'))
    c.append(package('domain_appears_after_import',{'Application':'import Library as L\ndomain Application\n'+function('return call L.answer()'),'Library':domain('Library',answer)},diagnostic='E_PARSE'))
    c.append(package('duplicate_domain_declaration',{'Application':'domain Application\ndomain Application\n'+function('return 42')},diagnostic='E_PARSE'))
    c.append(package('transitive_import_alias_is_not_reexport',{
        'Base':domain('Base',answer),'Middle':domain('Middle','public '+function('return call B.answer()',name='answer'),'import Base as B\n'),
        'Application':domain('Application',function('return call M.B.answer()'),'import Middle as M\n')},diagnostic='E_SCOPE'))
    c.append(package('unused_private_bad_module_import_checked',{'Application':domain('Application',function('return 42'),'import Library as L\n'),'Library':domain('Library',function('return false',name='wrong'))},diagnostic='E_TYPE',diagnostic_file='Library.rava',diagnostic_token='false'))
    return c


def manifest_cases() -> List[PackageCase]:
    valid=package('base',{'Application':domain('Application',function('return 42'))},output='42\n')
    original=valid.files['rava.toml'];c=[]
    def altered(name: str,text: str,code: str='E_MANIFEST',**kw: object) -> None:
        fs=dict(valid.files);fs['rava.toml']=text;c.append(replace(valid,name=name,files=fs,output=None,diagnostic=code,**kw))
    altered('manifest_invalid_toml','[project\n')
    altered('manifest_duplicate_project_key',original.replace('language = "0.0.1"','language = "0.0.1"\nlanguage = "0.0.1"'))
    altered('manifest_unknown_project_field',original.replace('[project]','[project]\nunknown = 1'))
    altered('manifest_unknown_root_table',original+'\n[unexpected]\nvalue = 1\n')
    altered('manifest_missing_project',original[original.index('[grants]'):])
    altered('manifest_missing_grants',original.replace('[grants]\n',''))
    for name,value in [('empty',''),('bool',False),('number',42),('array',[])]:altered('manifest_name_'+name,manifest({'Application':'Application.rava'},project={'name':value}))
    for field,values in [('language',['0.2',1,False]),('unicode',['999.0',16,False]),('markdown',['unknown',31,False])]:
        for index,value in enumerate(values):altered('manifest_'+field+'_'+str(index),manifest({'Application':'Application.rava'},project={field:value}))
    altered('manifest_modules_value_not_string',original.replace('"Application.rava"','42'))
    altered('manifest_invalid_domain_name',original.replace('"Application"','"bad.module"'))
    altered('manifest_empty_domain_name',original.replace('"Application"','""'))
    altered('manifest_missing_source',original.replace('Application.rava','missing.rava'),'E_MODULE_PATH')
    altered('manifest_absolute_source',original.replace('Application.rava','/tmp/rava-qa-missing.rava'),'E_MODULE_PATH')
    altered('manifest_parent_escape',original.replace('Application.rava','../outside.rava'),'E_MODULE_PATH',external_files={'outside.rava':valid.files['Application.rava']})
    altered('manifest_directory_source',original.replace('Application.rava','folder.rava'),'E_MODULE_PATH',directories=('folder.rava',))
    altered('manifest_wrong_extension',original.replace('Application.rava','application.txt'),'E_MODULE_PATH')
    altered('manifest_nul_source',original.replace('Application.rava','Application\\u0000.rava'),'E_MODULE_PATH')
    altered('manifest_duplicate_source_path',original+'"Other" = "Application.rava"\n','E_MODULE_PATH')
    altered('manifest_equivalent_source_path',original+'"Other" = "./Application.rava"\n','E_MODULE_PATH')
    altered('manifest_module_case_collision',original+'"APPLICATION" = "other.rava"\n','E_MODULE_PATH')
    p=c[-1];fs=dict(p.files);fs['other.rava']=domain('APPLICATION',function('return 1',name='value'));c[-1]=replace(p,files=fs)
    altered('manifest_source_case_collision',original+'"Other" = "APPLICATION.rava"\n','E_MODULE_PATH')
    altered('manifest_symlink_outside_package',original.replace('Application.rava','outside-link.rava'),'E_MODULE_PATH',external_files={'outside.rava':valid.files['Application.rava']},symlinks=(('outside-link.rava','../outside.rava'),))
    altered('manifest_duplicate_symlink_target',original+'"Other" = "alias.rava"\n','E_MODULE_PATH',symlinks=(('alias.rava','Application.rava'),))
    altered('manifest_duplicate_hardlink_target',original+'"Other" = "alias.rava"\n','E_MODULE_PATH',hardlinks=(('alias.rava','Application.rava'),))
    # A relative symlink that resolves to the mapped file within the root is valid.
    fs=dict(valid.files);fs['rava.toml']=original.replace('Application.rava','inside.rava')
    c.append(replace(valid,name='manifest_in_root_symlink',files=fs,symlinks=(('inside.rava','Application.rava'),)))
    fs=dict(valid.files);fs['rava.toml']=original.replace('Application.rava','./Application.rava')
    c.append(replace(valid,name='manifest_dot_relative_source',files=fs))
    read='[grants.input]\nkind = "file-read"\nroot = "./input"\nmaximum_bytes = 100\n'
    write='[grants.output]\nkind = "file-write"\nroot = "./output"\nmaximum_bytes = 100\npersistence = "written"\n'
    provider='[grants.speech]\nkind = "provider"\noperations = ["transcribe"]\nendpoints = ["https://speech.example.invalid"]\ncredential_env = "RAVA_QA_PRIVATE_TOKEN"\nmaximum_bytes = 100\ntimeout_nanoseconds = 1000000\n'
    for label,g in [('read',read),('write',write),('provider',provider)]:
        fs=dict(valid.files);fs['rava.toml']=manifest({'Application':'Application.rava'},grants=g);c.append(replace(valid,name='manifest_'+label+'_grant_is_declarative',files=fs))
        for value in ['0','-1','true','1.5','"100"']:altered('manifest_'+label+'_invalid_limit_'+value.replace('"','').replace('.','_'),manifest({'Application':'Application.rava'},grants=g.replace('maximum_bytes = 100','maximum_bytes = '+value)))
        altered('manifest_'+label+'_unknown_field',manifest({'Application':'Application.rava'},grants=g+'extra = true\n'))
    for bad in ['http://speech.example.invalid','https://speech.example.invalid/path','https://secret@speech.example.invalid','https://speech.example.invalid?token=x','https://speech.example.invalid#x','file:///tmp/source','https://']:
        altered('manifest_endpoint_'+str(len(c)),manifest({'Application':'Application.rava'},grants=provider.replace('https://speech.example.invalid',bad)))
    altered('manifest_write_invalid_persistence',manifest({'Application':'Application.rava'},grants=write.replace('written','sometimes')))
    altered('manifest_unknown_grant_kind',manifest({'Application':'Application.rava'},grants=read.replace('file-read','shell')))
    altered('manifest_provider_zero_timeout',manifest({'Application':'Application.rava'},grants=provider.replace('timeout_nanoseconds = 1000000','timeout_nanoseconds = 0')))
    altered('manifest_provider_empty_operations',manifest({'Application':'Application.rava'},grants=provider.replace('["transcribe"]','[]')))
    altered('manifest_adapter_unknown_grant',manifest({'Application':'Application.rava'},extra='[adapters.speech]\nimplementation = "speech-local"\nversion = "1.0"\ngrant = "missing"\n'))
    altered('manifest_adapter_unpinned_empty_version',manifest({'Application':'Application.rava'},grants=provider,extra='[adapters.speech]\nimplementation = "speech-local"\nversion = ""\ngrant = "speech"\n'))
    return c


def all_package_cases() -> List[PackageCase]:
    from package_boundaries import extra_source_cases
    return module_cases()+vocabulary_cases()+constant_cases()+graph_cases()+manifest_cases()+extra_source_cases()


def generated_package(rng: random.Random,index: int) -> PackageCase:
    length=rng.randrange(2,9);initial=rng.randrange(-1000,1001);steps=[rng.randrange(-20,21) for _ in range(length)]
    sources={}
    for i in range(length):
        name='Layer'+str(i)
        if i==0:body='return '+str(initial+steps[i]);imports=''
        else:body='return call Previous.value() + ('+str(steps[i])+')';imports='import Layer'+str(i-1)+' as Previous\n'
        sources[name]=domain(name,'public '+function(body,name='value'),imports)
    sources['Application']=domain('Application',function('return call Final.value()'),'import Layer'+str(length-1)+' as Final\n')
    items=list(sources.items());rng.shuffle(items)
    return package('generated_module_chain_'+str(index).zfill(4),dict(items),output=str(initial+sum(steps))+'\n')
