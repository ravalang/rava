#!/usr/bin/env python3
"""Native tagged-value, payload matching and graph-lifetime qualification."""
from __future__ import annotations
import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence, Tuple
from native_qualification import PROFILE_RANK, Qualification, SourceCase, source_case, run_command, SEED
from control_qualification import function, match
from record_graph_qualification import record, repeat
from value_qualification import literal

PROFILE = 'm02-variant-payload'
PROFILE_RANK.setdefault(PROFILE, 9)


def variant(name: str, cases: Sequence[Tuple[str, Optional[str]]]) -> str:
    return 'type '+name+' is either\n'+''.join('  '+('or ' if i else '')+case+(' with '+kind if kind else '')+'\n' for i,(case,kind) in enumerate(cases))


CHOICE = variant('Choice', [('Count','Int'),('Label','String'),('Empty',None)])
COLOR = variant('Color', [('Red',None),('Green',None),('Blue',None)])
BOX = record('Box', [('value','Int')])
WRAPPED = BOX+variant('Wrapped',[('Item','Box'),('Missing',None)])
TREE = variant('Tree',[('Leaf','Int'),('Branch','Children')])+record('Children',[('left','Tree'),('right','Tree')])
SUM_TREE = function(match('tree', [('is Tree.Leaf with value','return value'),('is Tree.Branch with children','return call sum tree(tree: children.left) + call sum tree(tree: children.right)')]), 'Int','sum tree','tree of Tree')


def selected_cases() -> List[SourceCase]:
    cases: List[SourceCase]=[]
    def good(name, source, output='42\n'):
        cases.append(source_case(name,source,profile=PROFILE,output=output,rules=('R013','R015','R023','R048')))
    def bad(name, source, diagnostic):
        cases.append(source_case(name,source,profile=PROFILE,diagnostic=diagnostic,rules=('R013','R015','R017','R023')))
    def unwrap(value):
        return match(value,[('is Choice.Count with value','yield value'),('is Choice.Label with text','yield 0'),('is Choice.Empty','yield -1')])

    good('variant_preflight',CHOICE+function('return '+unwrap('Choice.Count with 42')))
    good('variant_nullary_qualified',COLOR+function('return '+match('Color.Green',[('is Color.Red','yield 0'),('is Color.Green','yield 42'),('is Color.Blue','yield 1')])))
    good('variant_nullary_unqualified',COLOR+function('return '+match('Green',[('is Red','yield 0'),('is Green','yield 42'),('is Blue','yield 1')])))
    good('variant_payload_unqualified',CHOICE+function('return '+unwrap('Count with 42')))
    good('variant_single_nullary',variant('Ready',[('Done',None)])+function('return '+match('Done',[('is Done','yield 42')])))
    good('variant_single_payload',variant('Only',[('Value','Int')])+function('return '+match('Only.Value with 42',[('is Only.Value with n','yield n')])))
    good('variant_payload_whole_expression',CHOICE+function('return '+unwrap('Count with 6 times 7')))
    good('variant_negative_payload',CHOICE+function('return '+unwrap('Count with -42')),'-42\n')
    good('variant_nullary_suppresses_payload_read',CHOICE+function('return '+match('Empty',[('is Count with n','yield n'),('is Label with text','yield 0'),('is Empty','yield 42')])))
    good('variant_string_payload',CHOICE+function('return '+match('Label with "ação🙂"',[('is Label with text','yield text'),('otherwise','yield "missing"')]),'String'),'ação🙂\n')
    good('variant_exact_number_payload',variant('Measure',[('Amount','Number')])+function('return '+match('Amount with 0.1 + 0.2',[('is Amount with value','yield value')]),'Number'),'3/10\n')
    good('variant_bool_payload',variant('Flag',[('Value','Bool')])+function('return '+match('Value with true',[('is Value with enabled','yield enabled')]),'Bool'),'true\n')
    good('variant_unit_payload',variant('Signal',[('Value','Unit'),('Empty',None)])+function('return '+match('Value with ()',[('is Value with marker','yield marker'),('is Empty','yield ()')]),'Unit'),'')
    good('variant_unit_and_nullary_distinct',variant('Signal',[('Value','Unit'),('Empty',None)])+function('return (Value with ()) != Empty','Bool'),'true\n')
    good('variant_nested_record_payload',WRAPPED+function('return '+match('Item with Box { value: 42 }',[('is Item with box','yield box.value'),('is Missing','yield 0')])))
    good('variant_record_field_payload',CHOICE+record('Envelope',[('item','Choice')])+function('let wrapped be Envelope { item: Count with 42 }\nreturn '+unwrap('wrapped.item')))
    good('variant_nested_variant_payload',CHOICE+variant('Outer',[('Hold','Choice')])+function('return '+match('Hold with Count with 42',[('is Hold with item','yield '+unwrap('item'))])))
    good('variant_function_return',CHOICE+function('return Count with 42','Choice','make')+function('return '+unwrap('call make()')))
    good('variant_function_parameter',CHOICE+function('return '+unwrap('item'),'Int','unwrap','item of Choice')+function('return call unwrap(item: Count with 42)'))
    good('variant_function_subject_unchanged',CHOICE+function('return '+match('Count with 2',[('is Count with amount','yield it + amount'),('otherwise','yield 0')]),'Int','add','value of Int')+function('return call add(value: 40)'))
    good('variant_payload_shadowing',CHOICE+function('let value be 40\nlet extra be '+match('Count with 2',[('is Count with value','yield value'),('otherwise','yield 0')])+'return value+extra'))
    good('variant_payload_reused_name_other_arms',CHOICE+function('return '+match('Label with "forty-two"',[('is Count with value','yield "number"'),('is Label with value','yield value'),('is Empty','yield "empty"')]),'String'),'forty-two\n')
    good('variant_guard_false_falls_through',CHOICE+function('return '+match('Count with 42',[('is Count with first where first < 0','yield 0'),('is Count with second','yield second'),('otherwise','yield -1')])))
    good('variant_guarded_duplicate_cases',CHOICE+function('return '+match('Count with 42',[('is Count with n where false','yield 0'),('is Count with n where n == 42','yield n'),('is Count with n','yield -1'),('otherwise','yield 1')])))
    forever_bool=function('return call forever()','Bool','forever')
    good('variant_unmatched_case_skips_guard',CHOICE+forever_bool+function('return '+match('Empty',[('is Count with n where call forever()','yield n'),('is Count with unused','yield -1'),('is Label with text','yield 0'),('is Empty','yield 42')])))
    good('variant_matching_case_skips_later_guard',CHOICE+forever_bool+function('return '+match('Count with 42',[('is Count with n','yield n'),('is Label with text where call forever()','yield 0'),('otherwise','yield -1')])))
    good('variant_guard_accesses_record_payload',WRAPPED+function('return '+match('Item with Box { value: 42 }',[('is Item with box where box.value > 0','yield box.value'),('is Item with box','yield 0'),('is Missing','yield -1')])))
    good('variant_wildcard_guard_then_cases',COLOR+function('return '+match('Green',[('is anything where false','yield 0'),('is Red','yield 1'),('is Green','yield 42'),('is Blue','yield 2')])))
    good('variant_constructor_names_share_owners',variant('First',[('Missing',None)])+variant('Second',[('Missing',None)])+function('return '+match('First.Missing',[('is First.Missing','yield 42')])))
    good('variant_qualified_payload_collision',variant('First',[('Value','Int')])+variant('Second',[('Value','String')])+function('return '+match('First.Value with 42',[('is First.Value with item','yield item')])))
    good('variant_forward_record_payload',variant('Wrapped',[('Item','Box')])+BOX+function('return '+match('Wrapped.Item with Box { value: 42 }',[('is Wrapped.Item with item','yield item.value')])))
    good('variant_forward_variant_payload',variant('Outer',[('Hold','Inner')])+variant('Inner',[('Value','Int')])+function('return '+match('Outer.Hold with Inner.Value with 42',[('is Outer.Hold with inner','yield '+match('inner',[('is Inner.Value with n','yield n')]))])))
    good('variant_late_declaration',function('return '+match('Ready',[('is Ready','yield 42')]))+variant('LateState',[('Ready',None)]))
    good('variant_recursive_record_graph',TREE+SUM_TREE+function('return call sum tree(tree: Tree.Branch with Children { left: Tree.Leaf with 20, right: Tree.Leaf with 22 })'))
    good('variant_recursive_single_payload',variant('Recursive',[('End',None),('Next','Recursive')])+function('return '+match('Next with Next with End',[('is End','yield 0'),('is Next with child','yield '+match('child',[('is End','yield 1'),('is Next with leaf','yield 42')]))])))
    good('variant_mutual_recursive_signatures',variant('First',[('End',None),('Wrap','Second')])+variant('Second',[('Back','First')])+function('return '+match('First.Wrap with Second.Back with First.End',[('is First.End','yield 0'),('is First.Wrap with inner','yield 42')])))
    good('variant_record_and_case_same_name',record('Value',[('amount','Int')])+variant('Container',[('Value','Value')])+function('return '+match('Container.Value with Value { amount: 42 }',[('is Container.Value with wrapped','yield wrapped.amount')])))
    for name,expr,want in [
        ('enum_equal','Red is Color.Red','true'),('enum_different','Red != Green','true'),
        ('enum_declaration_order','Red < Blue','true'),('enum_order_reversed','Blue < Red','false'),
        ('enum_order_equal','Green <= Green','true')]:
        good(name,COLOR+function('return '+expr,'Bool'),want+'\n')
    for name,left,right,want in [
        ('payload_equal','Count with 42','Count with 42','true'),
        ('payload_different_value','Count with 42','Count with 41','false'),
        ('payload_different_case','Count with 42','Label with "42"','false'),
        ('payload_nullary_equal','Empty','Empty','true'),
        ('payload_normalization','Label with "é"','Label with "e\\u{301}"','false')]:
        good(name,CHOICE+function(f'return ({left}) is ({right})','Bool'),want+'\n')
    good('variant_record_structural_equality',WRAPPED+function('return (Item with Box { value: 42 }) is (Item with Box { value: 42 })','Bool'),'true\n')
    good('variant_recursive_equality',TREE+function('let leaf be Tree.Leaf with 21\nlet first_value be Tree.Branch with Children { left: leaf, right: leaf }\nlet second_value be Tree.Branch with Children { left: Tree.Leaf with 21, right: Tree.Leaf with 21 }\nreturn first_value is second_value','Bool'),'true\n')
    good('variant_conditional_merge',CHOICE+function('let choice be when true then (Count with 42) otherwise Empty\nreturn '+unwrap('choice')))
    good('variant_match_value_merge',CHOICE+function('let choice be '+match('true',[('is true','yield Count with 42'),('is false','yield Empty')])+'return '+unwrap('choice')))
    good('variant_early_return_payload',CHOICE+function('let result be '+match('Count with 42',[('is Count with amount','return amount'),('otherwise','yield "continue"')])+'return 0'))
    good('variant_statement_arms',CHOICE+function(match('Count with 42',[('is Count with amount','return amount'),('otherwise','yield ()')])+'return 0'))
    good('variant_pipeline_produces_payload',CHOICE+function('return take 40\n  then Count with it+2\n  yield '+unwrap('it').replace('\n','\n  ').rstrip()))
    good('variant_pipeline_transforms_payload',CHOICE+function('return take Count with 40\n  then '+unwrap('it').replace('\n','\n  ').rstrip()+'\n  then it+2\n  yield it'))
    good('variant_return_child_payload',WRAPPED+function('return '+match('Item with Box { value: 42 }',[('is Item with box','yield box'),('is Missing','yield Box { value: 0 }')]),'Box','make')+function('return call make().value'))
    loop_type=variant('LoopState',[('Running','Int'),('Complete','Int')])
    loop_body=match('state',[('is Running with remaining',match('remaining == 0',[('is true','next with Complete with 42'),('is false','next with Running with remaining-1')])),('is Complete with answer','finish with answer')])
    good('variant_repeat_changes_active_case',loop_type+function('return '+repeat('Running with 10000',loop_body)))
    good('variant_repeat_returns_variant',CHOICE+function('let choice be '+repeat('Count with 42','finish with state')+'return '+unwrap('choice')))
    good('variant_nested_repeat_payload',WRAPPED+function('let box be '+repeat('Item with Box { value: 42 }','let chosen be '+repeat('state',match('inner',[('is Item with box','finish with box'),('is Missing','finish with Box { value: 0 }')]),'inner')+'finish with chosen')+'return box.value'))
    retain=function(match('remaining',[('is 0','return choice'),('otherwise','return call retain(remaining: remaining-1, choice: choice)')]),'Choice','retain','remaining of Int, choice of Choice')
    good('variant_tail_keeps_payload',CHOICE+retain+function('return '+unwrap('call retain(remaining: 100000, choice: Count with 42)')))
    descend=function(match('choice',[('is Count with n',match('n == 0',[('is true','return 42'),('is false','return call descend(choice: Count with n-1)')])),('otherwise','return 0')]),'Int','descend','choice of Choice')
    good('variant_tail_replaces_payload',CHOICE+descend+function('return call descend(choice: Count with 100000)'))
    good('variant_render_enum',COLOR+function('return Color.Green','Color'),'Color.Green\n')
    good('variant_render_scalar_payload',CHOICE+function('return Count with 42','Choice'),'Choice.Count(42)\n')
    good('variant_render_string_payload',CHOICE+function('return Label with "Olá🙂"','Choice'),'Choice.Label("Olá🙂")\n')
    good('variant_render_record_payload',WRAPPED+function('return Item with Box { value: 42 }','Wrapped'),'Wrapped.Item(Box { value: 42 })\n')
    good('variant_render_in_record',CHOICE+record('Envelope',[('item','Choice')])+function('return Envelope { item: Empty }','Envelope'),'Envelope { item: Choice.Empty }\n')
    sample=CHOICE+function('return '+unwrap('Count with 42'))
    good('variant_crlf',sample.replace('\n','\r\n'))
    good('variant_bare_cr',sample.replace('\n','\r'))
    good('variant_final_newline_optional',sample.rstrip())

    bad('variant_missing_payload',CHOICE+function('return Count','Choice'),'E_TYPE')
    bad('variant_extra_payload',CHOICE+function('return Empty with 42','Choice'),'E_TYPE')
    bad('variant_payload_type',CHOICE+function('return Count with true','Choice'),'E_TYPE')
    bad('variant_nested_payload_type',WRAPPED+function('return Item with 42','Wrapped'),'E_TYPE')
    bad('variant_nominal_result',CHOICE+COLOR+function('return Count with 42','Color'),'E_TYPE')
    bad('variant_nominal_argument',CHOICE+COLOR+function('return value','Color','choose','value of Color')+function('return call choose(value: Count with 42)','Color'),'E_TYPE')
    bad('variant_nominal_comparison',CHOICE+COLOR+function('return Empty is Red','Bool'),'E_TYPE')
    bad('variant_record_comparison',WRAPPED+function('return (Item with Box { value: 1 }) is Box { value: 1 }','Bool'),'E_TYPE')
    bad('variant_payload_ordering',CHOICE+function('return (Count with 1) < (Count with 2)','Bool'),'E_TYPE')
    bad('variant_payload_free_case_in_payload_type_ordering',CHOICE+function('return Empty < Empty','Bool'),'E_TYPE')
    bad('variant_unknown_constructor',CHOICE+function('return Choice.Other','Choice'),'E_SCOPE')
    bad('variant_unknown_owner',CHOICE+function('return MissingOwner.Count with 42','Choice'),'E_SCOPE')
    bad('variant_unknown_payload_type',variant('Wrong',[('Value','Missing')])+function('return 42'),'E_TYPE')
    bad('variant_duplicate_cases',variant('Wrong',[('Value','Int'),('Value','Int')])+function('return 42'),'E_SCOPE')
    bad('variant_duplicate_declarations',COLOR+COLOR+function('return 42'),'E_SCOPE')
    bad('variant_record_type_collision',record('Choice',[('value','Int')])+CHOICE+function('return 42'),'E_SCOPE')
    bad('variant_builtin_type_collision',variant('Int',[('Value',None)])+function('return 42'),'E_SCOPE')
    duplicate=variant('First',[('Missing',None)])+variant('Second',[('Missing',None)])
    bad('variant_ambiguous_constructor',duplicate+function('return Missing','First'),'E_AMBIGUOUS_CONSTRUCTOR')
    bad('variant_ambiguous_pattern',duplicate+function('return '+match('First.Missing',[('is Missing','yield 42')])),'E_AMBIGUOUS_CONSTRUCTOR')
    duplicate_payload=variant('First',[('Value','Int')])+variant('Second',[('Value','String')])
    bad('variant_expected_type_keeps_ambiguity',duplicate_payload+function('return Value with 42','First'),'E_AMBIGUOUS_CONSTRUCTOR')
    bad('variant_pattern_wrong_owner',CHOICE+COLOR+function('return '+match('Count with 42',[('is Red','yield 0'),('otherwise','yield 42')])),'E_TYPE')
    bad('variant_pattern_omitted_payload',CHOICE+function('return '+match('Count with 42',[('is Count','yield 42'),('otherwise','yield 0')])),'E_TYPE')
    bad('variant_pattern_extra_payload',CHOICE+function('return '+match('Empty',[('is Empty with value','yield 42'),('otherwise','yield 0')])),'E_TYPE')
    bad('variant_pattern_on_scalar',CHOICE+function('return '+match('42',[('is Count with value','yield value'),('otherwise','yield 0')])),'E_TYPE')
    bad('variant_uncovered_cases',CHOICE+function('return '+match('Count with 42',[('is Count with value','yield value')])),'E_EXHAUSTIVE')
    bad('variant_guard_leaves_case_uncovered',CHOICE+function('return '+match('Count with 42',[('is Count with value where value > 0','yield value'),('is Label with text','yield 0'),('is Empty','yield 1')])),'E_EXHAUSTIVE')
    bad('variant_repeated_unguarded_case',CHOICE+function('return '+match('Count with 42',[('is Count with value','yield value'),('is Count with other','yield other'),('otherwise','yield 0')])),'E_UNREACHABLE')
    bad('variant_repeated_qualified_case',CHOICE+function('return '+match('Count with 42',[('is Count with value','yield value'),('is Choice.Count with other','yield other'),('otherwise','yield 0')])),'E_UNREACHABLE')
    bad('variant_guard_after_covered_case',CHOICE+function('return '+match('Count with 42',[('is Count with value','yield value'),('is Count with other where false','yield other'),('otherwise','yield 0')])),'E_UNREACHABLE')
    bad('variant_otherwise_after_all_cases',COLOR+function('return '+match('Red',[('is Red','yield 1'),('is Green','yield 2'),('is Blue','yield 3'),('otherwise','yield 4')])),'E_UNREACHABLE')
    bad('variant_payload_binding_escape',CHOICE+function('let chosen be '+unwrap('Count with 42')+'return value'),'E_SCOPE')
    bad('variant_payload_redeclared_in_arm',CHOICE+function('return '+match('Count with 42',[('is Count with value','let value be 1\nyield value'),('otherwise','yield 0')])),'E_SCOPE')
    bad('variant_payload_wrong_guard_type',CHOICE+function('return '+match('Count with 42',[('is Count with value where value','yield value'),('otherwise','yield 0')])),'E_TYPE')
    bad('variant_branch_types',CHOICE+function('let value be '+match('Count with 42',[('is Count with value','yield value'),('otherwise','yield "fallback"')])+'return 42'),'E_TYPE')
    bad('variant_arm_fallthrough',CHOICE+function('return '+match('Count with 42',[('is Count with value','let selected be value'),('otherwise','yield 0')])),'E_MISSING_RETURN')
    bad('variant_statement_arm_fallthrough',CHOICE+function(match('Count with 42',[('is Count with value','let selected be value'),('otherwise','yield ()')])+'return 42'),'E_MISSING_RETURN')
    bad('variant_perform_value',CHOICE+function('perform Count with 42\nreturn 42'),'E_TYPE')
    bad('variant_condition_requires_bool',CHOICE+function('return when Empty then 42 otherwise 0'),'E_TYPE')
    bad('variant_projection_requires_record',CHOICE+function('return (Count with 42).value'),'E_TYPE')
    bad('variant_repeat_nominal_state',CHOICE+COLOR+function('return '+repeat('Count with 42','next with Red')),'E_TYPE')
    bad('variant_empty_declaration','type Nothing is either\n'+function('return 42'),'E_PARSE')
    bad('variant_lowercase_type','type choice is either\n  Ready\n'+function('return 42'),'E_PARSE')
    bad('variant_lowercase_case','type Choice is either\n  ready\n'+function('return 42'),'E_PARSE')
    bad('variant_missing_or','type Choice is either\n  First\n  Second\n'+function('return 42'),'E_PARSE')
    bad('variant_or_without_case','type Choice is either\n  First\n  or\n'+function('return 42'),'E_PARSE')
    bad('variant_missing_payload_expression',CHOICE+function('return Count with','Choice'),'E_PARSE')
    good('variant_enum_order_uses_declaration',variant('Order',[('Zulu',None),('Alpha',None)])+function('return Zulu < Alpha','Bool'),'true\n')
    for spelling in ['Color . Red','Color. Red','Color .Red']:
        bad('variant_qualified_path_gap_'+str(len(cases)),COLOR+function('return '+spelling,'Color'),'E_PARSE')
    bad('variant_constructor_requires_operand_grouping',CHOICE+function('return 1 + Count with 42','Choice'),'E_PARSE')
    bad('variant_reserved_payload_binding',CHOICE+function('return '+match('Count with 42',[('is Count with it','yield 42'),('otherwise','yield 0')])),'E_SCOPE')
    return cases


@dataclass(frozen=True)
class GeneratedTree:
    case: SourceCase
    total: int
    leaves: int


def generated_tree(rng: random.Random, index: int) -> GeneratedTree:
    def subtree(depth):
        if depth>=4 or rng.randrange(3)==0:
            n=rng.randrange(-10**25,10**25)
            return f'Tree.Leaf with {n}',n,1
        left,a,na=subtree(depth+1);right,b,nb=subtree(depth+1)
        fields=[('left',left),('right',right)];rng.shuffle(fields)
        payload='Children { '+', '.join(k+': '+v for k,v in fields)+' }'
        return 'Tree.Branch with '+payload,a+b,na+nb
    expression,total,leaves=subtree(0)
    text=TREE+SUM_TREE+function('return call sum tree(tree: '+expression+')')
    return GeneratedTree(source_case(f'generated_variant_tree_{index:04}',text,profile=PROFILE,output=f'{total}\n',rules=('R013','R019','R023')),total,leaves)


def diagnostic_cases():
    return [
        ('payload_type',CHOICE+function('return Count with true','Choice'),'E_TYPE',b'true'),
        ('missing_payload',CHOICE+function('return Count','Choice'),'E_TYPE',b'Count'),
        ('extra_payload',CHOICE+function('return Empty with 42','Choice'),'E_TYPE',b'Empty'),
        ('unknown_qualified_case',CHOICE+function('return Choice.Other','Choice'),'E_SCOPE',b'Choice.Other'),
        ('nominal_return',CHOICE+COLOR+function('return Count with 42','Color'),'E_TYPE',b'Count with 42'),
        ('unknown_payload_type',variant('Wrong',[('Value','Missing')])+function('return 42'),'E_TYPE',b'Missing'),
        ('payload_arity_pattern',CHOICE+function('return '+match('Empty',[('is Empty with item','yield 42'),('otherwise','yield 0')])),'E_TYPE',b'Empty'),
    ]


def runtime_cases():
    states=variant('LoopState',[('Running','Int'),('Complete','Int')])
    loop=states+function('return '+repeat('Running with 100000',match('state',[('is Running with remaining',match('remaining == 0',[('is true','next with Complete with 42'),('is false','next with Running with remaining-1')])),('is Complete with result','finish with result')])))
    tail=CHOICE+function(match('choice',[('is Count with n',match('n == 0',[('is true','return 42'),('is false','return call descend(choice: Count with n-1)')])),('otherwise','return 0')]),'Int','descend','choice of Choice')+function('return call descend(choice: Count with 100000)')
    forever=variant('BudgetState',[('Again',None)])+function('return '+repeat('Again','next with Again'))
    return [
        ('variant_repeat_bounded_100000',loop,{'RAVA_MAX_FRAMES':'2','RAVA_MAX_VALUES':'16','RAVA_MAX_HEAP_BYTES':'4096'},0,'42\n',''),
        ('variant_tail_bounded_100000',tail,{'RAVA_MAX_FRAMES':'1','RAVA_MAX_VALUES':'16','RAVA_MAX_HEAP_BYTES':'4096'},0,'42\n',''),
        ('variant_loop_execution_budget',forever,{'RAVA_MAX_STEPS':'300','RAVA_MAX_FRAMES':'2','RAVA_MAX_VALUES':'8'},70,'','execution step'),
    ]


class VariantQualification(Qualification):
    def diagnostic_spans(self):
        for name,text,code,token in diagnostic_cases():
            for ending,separator in [('lf','\n'),('crlf','\r\n'),('cr','\r')]:
                data=('# ação 🙂\n'+text).replace('\n',separator).encode()
                source,_=self.new_source(data);observed=self.invoke(['check',source,'--json'])
                problem=self.process_problem(observed,1)
                if not problem:
                    try:
                        diagnostic=next(d for d in json.loads(observed.stderr)['diagnostics'] if d['code']==code)
                        label=next(l for l in diagnostic['labels'] if l['primary'])
                        point=data.rindex(token)
                        if (label['start'],label['end'])!=(point,point+len(token)):problem='diagnostic span differs from the original expression'
                    except (ValueError,KeyError,StopIteration,TypeError) as error:problem='structured diagnostic unavailable: '+str(error)
                self.record('variant_span_'+name+'_'+ending,not problem,category='diagnostics',processes=[observed],problem=problem,source=data,rules=('R013','R023','R071'))

    def runtime_boundaries(self):
        for name,text,limits,status,expected,message in runtime_cases():
            source,executable=self.new_source(text.encode());built=self.invoke(['build',source,'-o',executable]);processes=[built];problem=self.process_problem(built)
            if not problem:
                env={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')};env.update(limits)
                observed=run_command([executable],cwd=source.parent,environment=env,timeout=self.timeout);processes.append(observed)
                problem=self.process_problem(observed,status)
                if not problem and (observed.stdout!=expected or message not in observed.stderr):problem='variant runtime output or configured limit differs'
            self.record(name,not problem,category='runtime_bounds',processes=processes,problem=problem,source=text.encode(),rules=('R019','R048'))

    def frontend_limits(self):
        cases=[
            ('variant_cases',variant('Large',[(f'Case{i}',None) for i in range(129)])),
            ('variant_count',''.join(variant(f'Variant{i}',[(f'Case{i}',None)]) for i in range(1025))),
            ('variant_name',variant('T'+'x'*256,[('Ready',None)])),
            ('variant_case_name',variant('Choice',[('T'+'x'*256,None)])),
        ]
        for name,text in cases:
            data=(text+function('return 42')).encode();source,_=self.new_source(data);observed=self.invoke(['check',source,'--json']);problem=self.diagnostic_problem(observed,'E_LIMIT')
            self.record(name+'_limit',not problem,category='frontend_limits',processes=[observed],problem=problem,source=data)

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():
            raise ValueError('a built compiler and static runtime archive are required')
        with tempfile.TemporaryDirectory(prefix='rava variant payload ') as folder:
            self.root=Path(folder)
            cases=selected_cases()
            self.source_test(cases[0])
            if self.results[-1]['status']!='passed':
                return self.write_report()
            for case in cases[1:]:self.source_test(case)
            self.diagnostic_spans()
            self.runtime_boundaries()
            self.frontend_limits()
            rng=random.Random(self.seed)
            for i in range(self.generated):self.source_test(generated_tree(rng,i).case)
            if self.malformed:self.malformed_tests([c.source for c in cases if c.output is not None])
        result=self.write_report()
        result['generated_variant_trees']=self.generated
        result['generated_arithmetic_cases']=0
        self.report.write_text(json.dumps(result,indent=2,ensure_ascii=False)+'\n')
        return result


def main(arguments:Optional[Sequence[str]]=None)->int:
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--compiler',type=Path,required=True);p.add_argument('--runtime',type=Path,required=True);p.add_argument('--report',type=Path,required=True)
    p.add_argument('--generated',type=int,default=32);p.add_argument('--malformed',type=int,default=128)
    p.add_argument('--seed',type=int,default=SEED);p.add_argument('--timeout',type=float,default=90)
    args=p.parse_args(arguments)
    if args.generated<0 or args.malformed<0 or args.timeout<=0:p.error('counts must be non-negative and timeout positive')
    q=VariantQualification(args.compiler,args.runtime,args.report,profile=PROFILE,timeout=args.timeout,seed=args.seed,generated=args.generated,malformed=args.malformed)
    try:report=q.run()
    except (OSError,ValueError) as error:print(str(error),file=sys.stderr);return 2
    print(report['counts']);return 0 if report['success'] else 1

if __name__=='__main__':sys.exit(main())
