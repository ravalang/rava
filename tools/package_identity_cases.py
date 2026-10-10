"""Interface identities under source, signature and dependency revisions."""
from __future__ import annotations
from dataclasses import dataclass, replace
from typing import List
from control_qualification import function
from package_cases import PackageCase, domain, package

BASE_LIBRARY='''domain Library

public type Item has
  value of Int

public alias Label to String

public type Status is either
  Ready
  or Missing

public def answer(value of Int) ret Int =
  return value+2

def allowed(value of Int) ret Bool =
  return value > 0

public rule positive for Int =
  call allowed(value: it)

def unused() ret Int =
  return 11
'''
BASE_APPLICATION='''domain Application
import Library as Lib

public def item value(for item of Lib.Item) ret Int =
  return item.value

def main() ret Int =
  return call Lib.answer(value: 40)
'''


def baseline(name: str='identity_base') -> PackageCase:
    return package(name,{'Library':BASE_LIBRARY,'Application':BASE_APPLICATION},output='42\n')


@dataclass(frozen=True)
class IdentityCase:
    name: str
    revised: PackageCase
    observed_module: str
    interface_equal: bool
    source_equal: bool=False


def identity_cases() -> List[IdentityCase]:
    base=baseline();result=[]
    def case(name: str,library: str=BASE_LIBRARY,app: str=BASE_APPLICATION,*,module: str='Library',same: bool=True) -> None:
        revised=package(name,{'Library':library,'Application':app},output=None)
        result.append(IdentityCase(name,revised,module,same))
    case('interface_ignores_comments','# project commentary\n'+BASE_LIBRARY)
    case('interface_ignores_block_width',BASE_LIBRARY.replace('  ','    '))
    case('interface_ignores_private_body',BASE_LIBRARY.replace('return 11','return 19'))
    case('interface_ignores_unrelated_private_declaration',BASE_LIBRARY+'\ndef unrelated() ret Bool =\n  return true\n')
    case('interface_ignores_public_function_body',BASE_LIBRARY.replace('return value+2','return value+3'))
    case('interface_ignores_local_parameter_name',BASE_LIBRARY.replace('public def answer(value of Int)','public def answer(value input of Int)').replace('return value+2','return input+2'))
    moved=BASE_LIBRARY.replace('def unused() ret Int =\n  return 11\n','').replace('domain Library\n','domain Library\n\ndef unused() ret Int =\n  return 11\n',1)
    case('interface_ignores_declaration_order',moved)
    case('interface_tracks_public_field_name',BASE_LIBRARY.replace('  value of Int','  amount of Int',1),BASE_APPLICATION.replace('item.value','item.amount'),same=False)
    case('interface_tracks_alias_target',BASE_LIBRARY.replace('public alias Label to String','public alias Label to Int'),same=False)
    case('interface_tracks_variant_case',BASE_LIBRARY.replace('  or Missing','  or Unavailable'),same=False)
    case('interface_tracks_function_label',BASE_LIBRARY.replace('answer(value of Int)','answer(input of Int)').replace('return value+2','return input+2'),BASE_APPLICATION.replace('Lib.answer(value: 40)','Lib.answer(input: 40)'),same=False)
    case('interface_tracks_effect_set',BASE_LIBRARY.replace('answer(value of Int) ret Int =','answer(value of Int) ret Int requires [Console] ='),BASE_APPLICATION.replace('def main() ret Int =','def main() ret Int requires [Console] ='),same=False)
    case('interface_tracks_rule_dependency',BASE_LIBRARY.replace('return value > 0','return value > 1'),same=False)
    case('interface_tracks_public_rule_body',BASE_LIBRARY.replace('call allowed(value: it)','it > 1'),same=False)
    case('interface_tracks_public_export_set',BASE_LIBRARY+'\npublic def extra() ret Bool =\n  return true\n',same=False)
    case('interface_resolves_import_alias_identity',app=BASE_APPLICATION.replace('as Lib','as Models').replace('Lib.','Models.'),module='Application')
    expanded=package('interface_ignores_unrelated_module',{
        'Aardvark':domain('Aardvark',function('return 0',name='unused')),
        'Library':BASE_LIBRARY,'Application':BASE_APPLICATION})
    result.append(IdentityCase('interface_ignores_unrelated_module',expanded,'Library',True,True))
    moved=package('interface_ignores_module_path',{'Library':BASE_LIBRARY,'Application':BASE_APPLICATION},
                  paths={'Library':'src/lib.rava','Application':'src/app.rava'})
    result.append(IdentityCase('interface_ignores_module_path',moved,'Library',True,True))
    return result
