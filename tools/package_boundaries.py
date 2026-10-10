"""Bounded package initialization and malformed filesystem inputs."""
from __future__ import annotations
from dataclasses import replace
from typing import Dict,List
from control_qualification import function
from package_cases import PackageCase,domain,package


def extra_source_cases() -> List[PackageCase]:
    cases=[]
    source='let answer be call identity(answer: 42)\n'+function('return answer',name='identity',parameters='answer of Int')+function('return answer')
    cases.append(package('constant_parameter_shadowing_is_lexical',{'Application':domain('Application',source)},output='42\n'))
    source='let cached be function read\nlet answer be call cached()\n'+function('return answer',name='read')+function('return answer')
    cases.append(package('constant_cycle_through_function_value',{'Application':domain('Application',source)},diagnostic='E_INIT_CYCLE'))
    source='let function value be 42\n'+function('return 42')
    # The language has single-word local bindings; delimiters remain syntax.
    cases.append(package('binding_name_is_not_multiword',{'Application':domain('Application',source)},diagnostic='E_SCOPE',syntax_valid=False))
    sources={
        'Base':domain('Base','public type Item has\n  value of Int\npublic '+function('return Item { value: 42 }','Item','item')),
        'Left':domain('Left','public '+function('return call Shared.item()','Shared.Item','get'),'import Base as Shared\n'),
        'Right':domain('Right','public '+function('return item.value','Int','read','item of Shared.Item'),'import Base as Shared\n'),
        'Application':domain('Application',function('return call R.read(item: call L.get())'),'import Left as L\nimport Right as R\n')}
    cases.append(package('diamond_imports_share_defining_type_identity',sources,output='42\n'))
    # Both modules own a public Item; aliases identify which nominal value is used.
    sources['Right']=domain('Right','public type Item has\n  value of Int\npublic '+function('return item.value','Int','read','item of Item'))
    cases.append(package('diamond_same_spelling_keeps_nominal_types_distinct',sources,diagnostic='E_TYPE'))
    # Each module owns its noun bindings, even when their spelling is identical.
    modules={
        'Left':domain('Left',"type Team has\n  ids of List of Int\n"+function('return team.ids','List of Int','administrators','for team of Team')+"noun team names Team\nmembers administrators of Team use administrators\nA valid team must have at least 2 administrators\npublic "+function('return Team { ids: [1,2] } satisfies valid team','Bool','check')),
        'Right':domain('Right',"type Team has\n  ids of List of Int\n"+function('return team.ids','List of Int','administrators','for team of Team')+"noun team names Team\nmembers administrators of Team use administrators\nA valid team must have at least 3 administrators\npublic "+function('return Team { ids: [1,2] } satisfies valid team','Bool','check')),
        'Application':domain('Application',function('return (call L.check(), call R.check())','Pair of Bool and Bool'),'import Left as L\nimport Right as R\n')}
    cases.append(package('same_noun_and_rule_names_remain_module_local',modules,output='(true, false)\n'))
    closures={
        'forward_closure': 'let answer be call add(value: 40)\nlet add be function(value of Int) ret Int =\n  return value+offset\nlet offset be 2\n',
        'dependent_closure': 'let answer be call add(value: 40)\nlet add be forward\nlet forward be function(value of Int) ret Int =\n  return value+offset\nlet offset be 2\n',
        'higher_order_closure': 'let answer be call apply(using: add, value: 40)\nlet add be function(value of Int) ret Int =\n  return value+offset\nlet offset be 2\ndef apply with any T(using f of Function(value of T) ret (T) requires [], value of T) ret T =\n  return call f(value: value)\n',
        'nested_closure': 'let answer be call outer(value: 40)\nlet outer be function(value of Int) ret Int =\n  let inner be function() ret Int =\n    return value+offset\n  return call inner()\nlet offset be 2\n',
        'rule_closure': 'let answer be when 42 satisfies enough then 42 otherwise 0\nrule enough for Int =\n  call test(value: it)\nlet test be function(value of Int) ret Bool =\n  return value>=offset\nlet offset be 40\n',
        'generic_capture': 'let answer be call identity(value: 42)\nlet identity be function generic\ndef generic with any T(value of T) ret T =\n  let read be function() ret Int =\n    return offset\n  let ignored be call read()\n  return value\nlet offset be 2\n',
    }
    for name,source in closures.items():
        cases.append(package('constant_'+name,{'Application':domain('Application',source+function('return answer'))},output='42\n'))
    source=function('let size be function(of items of List of Int) ret Nat =\n  return 42\nreturn call Core.size(of: [1,2])','Nat')
    cases.append(package('core_call_bypasses_local_binding',{'Application':domain('Application',source)},output='2\n'))
    return cases


def budget_cases() -> List[PackageCase]:
    modules={'Module'+str(index):domain('Module'+str(index),function('return 1',name='value')) for index in range(257)}
    return [package('package_module_count_is_bounded',modules,diagnostic='E_LIMIT')]


def once_only_case() -> PackageCase:
    count='def count(remaining of Int, total of Int) ret Int =\n  return when remaining is 0 then total otherwise call count(remaining: remaining-1, total: total+1)\n'
    library='let cached be call count(remaining: 4000, total: 0)\n'+count+'public '+function('return cached',name='read')
    app=function('return '+' + '.join('call L.read()' for _ in range(64)))
    return package('module_constant_initializer_executes_once',{'Library':domain('Library',library),'Application':domain('Application',app,'import Library as L\n')},output='256000\n')


def once_only_limits() -> Dict[str,str]:
    return {'RAVA_MAX_STEPS':'300000','RAVA_MAX_FRAMES':'24','RAVA_MAX_VALUES':'8192','RAVA_MAX_HEAP_BYTES':'2097152','RAVA_REFERENCE_MAX_INSTRUCTIONS':'500000'}
