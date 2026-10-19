"""Source acceptance derived from R031–R046 and the canonical examples."""
from __future__ import annotations
from fractions import Fraction
from pathlib import Path
from typing import List
from control_qualification import function, match
from native_qualification import SourceCase, source_case, PROFILE_RANK
from record_graph_qualification import record
from option_outcome_qualification import option_match

ROOT = Path(__file__).resolve().parent.parent
PROFILE = 'm03-narrative-complete'
PROFILE_RANK.setdefault(PROFILE, 13)
POSITIVE = 'rule positive for Int =\n  it > 0\n'
SMALL = 'rule small for Int =\n  it < 100\n'
BOOL = lambda value: 'true' if value else 'false'


def query(source: str, row: str, *stages: str, parallel: bool = False) -> str:
    return 'from '+source+' as '+row+(' in parallel' if parallel else '')+'\n'+''.join('  '+stage+'\n' for stage in stages).rstrip()


class Cases:
    def __init__(self):
        self.cases: List[SourceCase] = []

    def good(self, name, source, expected, rules=('R031','R032','R039','R040')):
        self.cases.append(source_case(name,source,profile=PROFILE,output=expected,rules=rules))

    def bad(self, name, source, code='E_TYPE', rules=('R031','R032','R039','R043')):
        self.cases.append(source_case(name,source,profile=PROFILE,diagnostic=code,rules=rules))


def canonical_cases() -> List[SourceCase]:
    cases=Cases(); examples=ROOT/'docs/spec/v0.1/examples'
    team=(examples/'20-executable-team-rule.rava').read_text()
    for label,values,expected in [
        ('empty',[],False),('two',[(1,True),(2,True)],False),
        ('three',[(1,True),(2,True),(3,True)],True),
        ('duplicate',[(1,True),(1,True),(2,True)],False),
        ('nonadministrator',[(1,True),(2,True),(3,False)],False),
        ('mixed',[(1,True),(1,False),(2,True),(3,True)],True),
    ]:
        members='['+', '.join('Member { id: '+str(i)+', administrator: '+BOOL(flag)+' }' for i,flag in values)+']'
        source=team+'\n'+function('return call acceptable(for: Team { members: '+members+' })','Bool')
        cases.good('canonical_team_'+label,source,BOOL(expected)+'\n',('R033','R034','R040'))
    grouped=(examples/'07-grouped-report.rava').read_text()
    source=grouped+'\n'+function('return call report(for: [Sale { region: "West", amount: 5 }, Sale { region: "East", amount: 3 }, Sale { region: "West", amount: 7 }])','List of RegionalReport')
    cases.good('canonical_grouped_report',source,'[RegionalReport { region: "East", total: 3 }, RegionalReport { region: "West", total: 12 }]\n')
    joins=(examples/'08-joins.rava').read_text()
    customers='[Customer { id: 1, name: "Lina" }, Customer { id: 2, name: "Ada" }]'
    orders='[Order { customer_id: 1, amount: 10 }, Order { customer_id: 1, amount: 20 }]'
    cases.good('canonical_inner_join',joins+'\n'+function('return call orders by customer(customers: '+customers+', orders: '+orders+')','List of (Pair of Customer and Order)'),
        '[(Customer { id: 1, name: "Lina" }, Order { customer_id: 1, amount: 10 }), (Customer { id: 1, name: "Lina" }, Order { customer_id: 1, amount: 20 })]\n',('R042',))
    cases.good('canonical_left_join',joins+'\n'+function('return call including unmatched(customers: '+customers+', orders: '+orders+')','List of (Pair of Customer and (Option of Order))'),
        '[(Customer { id: 1, name: "Lina" }, present(Order { customer_id: 1, amount: 10 })), (Customer { id: 1, name: "Lina" }, present(Order { customer_id: 1, amount: 20 })), (Customer { id: 2, name: "Ada" }, absent)]\n',('R042',))
    path=(examples/'15-safe-literal-path.rava').read_text()
    cases.good('canonical_path_present',path+'\n'+function('return call postcode(for: Person { address: present with Address { postcode: "1000" } })','Option of String'),'present("1000")\n',('R045',))
    cases.good('canonical_path_absent',path+'\n'+function('return call postcode(for: Person { address: absent })','Option of String'),'absent\n',('R045',))
    return cases.cases


def rule_cases() -> List[SourceCase]:
    c=Cases(); good,bad=c.good,c.bad
    for value in [-1,0,42]:
        good('rule_boolean_'+str(value).replace('-','minus'),POSITIVE+function('return '+str(value)+' satisfies positive','Bool'),BOOL(value>0)+'\n')
    good('rule_nested_reference',POSITIVE+'rule reasonable for Int =\n  (it satisfies positive) and it < 100\n'+function('return 42 satisfies reasonable','Bool'),'true\n')
    good('rule_forward_reference','rule reasonable for Int =\n  it satisfies positive\n'+POSITIVE+function('return 42 satisfies reasonable','Bool'),'true\n')
    good('rule_multiword','rule a positive amount for Int =\n  it > 0\n'+function('return 42 satisfies a positive amount','Bool'),'true\n')
    good('rule_escaped_name','rule `positive or zero` for Int =\n  it >= 0\n'+function('return 0 satisfies `positive or zero`','Bool'),'true\n')
    checked=match('42 must satisfy positive',[('is perfect with checked','yield checked.value'),('is imperfect with reason','yield 0')])
    good('validation_exposes_checked_value',POSITIVE+function('return '+checked),'42\n')
    failed=match('(-3) must satisfy positive',[('is perfect with checked','yield 0'),('is imperfect with reason','yield reason.subject')])
    good('violation_retains_original_subject',POSITIVE+function('return '+failed),'-3\n')
    good('violation_has_rule_identity',POSITIVE+function('return '+match('0 must satisfy positive',[('is perfect with checked','yield "unexpected"'),('is imperfect with reason','yield reason.rule_name')]),'String'),'positive\n')
    good('validation_function_signature',POSITIVE+function('return value must satisfy positive','Outcome of (Validated of Int by positive) because RuleViolation of (Int)','validate','value of Int')+function('return '+match('call validate(value: 42)',[('is perfect with value','yield value.value'),('is imperfect with reason','yield 0')])),'42\n')
    good('rule_predicate_with_generic_call','def identity with any Item(value of Item) ret Item =\n  return value\n'+ 'rule positive for Int =\n  call identity(value: it) > 0\n'+function('return 42 satisfies positive','Bool'),'true\n')
    good('rule_list_subject','rule enough for List of Int =\n  at least 2 of it as number satisfy number > 0\n'+function('return [1, -1, 2] satisfies enough','Bool'),'true\n')
    for value,expected in [(42,0),(-1,1)]:
        good('assessment_concerns_'+str(value).replace('-','minus'),POSITIVE+function('let review be '+str(value)+' should satisfy positive\nreturn call size(of: review.concerns)','Nat'),str(expected)+'\n')
    good('assessment_keeps_false_subject',POSITIVE+function('let review be (-3) should satisfy positive\nreturn review.value'),'-3\n')
    good('assessment_concern_name',POSITIVE+function('let review be 0 should satisfy positive\nreturn '+match('extract first from (review.concerns)',[('is present with concern','yield concern.rule_name'),('is absent','yield "unexpected"')]),'String'),'positive\n')
    good('assessments_same_subject_combine',POSITIVE+SMALL+function('let first be 0 should satisfy positive\nlet second be 0 should satisfy small\nreturn '+match('call combine assessments(first: first, second: second)',[('is perfect with review','yield call size(of: review.concerns)'),('is imperfect with reason','yield call size(of: [1])')]),'Nat'),'1\n')
    good('assessments_duplicate_concerns_retained',POSITIVE+function('let first be 0 should satisfy positive\nlet second be 0 should satisfy positive\nreturn '+match('call combine assessments(first: first, second: second)',[('is perfect with review','yield call size(of: review.concerns)'),('is imperfect with reason','yield call size(of: [1])')]),'Nat'),'2\n')
    good('assessments_different_subjects',POSITIVE+function('let first be 0 should satisfy positive\nlet second be (-1) should satisfy positive\nreturn '+match('call combine assessments(first: first, second: second)',[('is perfect with review','yield review.value is 999'),('is imperfect with reason','yield reason is AssessmentIssue.DifferentSubjects')]),'Bool'),'true\n')
    good('assessment_query_results_remain_values',POSITIVE+function('let reviews be '+query('[0, 42, -1]','value','then transform each to value should satisfy positive as review')+'\nreturn '+query('reviews','review','then transform each to review.value as value'),'List of Int'),'[0, 42, -1]\n')
    boxed=record('Box',[('value','Int')])+'rule acceptable for Box =\n  its value > 0\n'
    good('revalidate_updated_value',boxed+function('let original be Box { value: 42 }\nreturn '+match('original must satisfy acceptable',[('is perfect with checked','let changed be Box { value: checked.value.value - 42 }\nyield changed satisfies acceptable'),('is imperfect with reason','yield true')]),'Bool'),'false\n')
    good('rule_call_preserves_outer_subject',POSITIVE+function('let valid be 1 satisfies positive\nreturn it','Int','original','value of Int')+function('return call original(value: 42)'),'42\n')
    good('rule_in_closure',POSITIVE+function('let callback be function(value of Int) ret Bool =\n  return it satisfies positive\nreturn call callback(value: 42)','Bool'),'true\n')
    good('rule_over_set','rule enough for Set of Int =\n  at least 3 of it as value satisfy value > 0\n'+function('return (a set of Int with [1, 1, 2]) satisfies enough','Bool'),'false\n')
    bad('rule_predicate_requires_bool','rule wrong for Int =\n  it + 1\n'+function('return 42'))
    bad('rule_subject_requires_matching_type',POSITIVE+function('return "42" satisfies positive','Bool'))
    bad('rule_unknown_name',function('return 42 satisfies missing','Bool'),'E_VOCABULARY')
    bad('rule_duplicate_name',POSITIVE+POSITIVE+function('return 42'),'E_VOCABULARY')
    noisy=function('return value > 0','Bool','noisy','value of Int').replace('ret Bool =','ret Bool requires [Console] =')
    bad('rule_cannot_call_effectful_function',noisy+'rule positive for Int =\n  call noisy(value: it)\n'+function('return 42'),'E_EFFECT')
    bad('rule_cannot_propagate_outward','rule valid for Int =\n  (perfect with it)? > 0\n'+function('return 42'),'E_EXIT_TARGET')
    bad('validation_does_not_implicitly_unwrap',POSITIVE+function('return 42 must satisfy positive'))
    bad('satisfies_does_not_grant_evidence',POSITIVE+function('let ok be value satisfies positive\nreturn value','Validated of Int by positive','wrong','value of Int')+function('return 42'))
    bad('validated_identity_is_rule_specific',POSITIVE+SMALL+function('return value','Validated of Int by small','wrong','value of Validated of Int by positive')+function('return 42'))
    bad('cannot_construct_validated_evidence',POSITIVE+function('return Validated { value: 42 }','Validated of Int by positive'))
    bad('discarded_validation_is_type_error',POSITIVE+function('perform 42 must satisfy positive\nreturn 42'))
    bad('discarded_assessment_is_type_error',POSITIVE+function('perform 42 should satisfy positive\nreturn 42'))
    bad('unconsumed_assessment',POSITIVE+function('let review be 42 should satisfy positive\nreturn 42'),'E_UNCONSUMED_RESULT')
    bad('unconsumed_assessment_on_one_branch',POSITIVE+function('let review be value should satisfy positive\nreturn when value > 0 then review.value otherwise 0','Int','maybe','value of Int')+function('return call maybe(value: 42)'),'E_UNCONSUMED_RESULT')
    bad('unused_rule_body_still_checked','rule wrong for Int =\n  missing > 0\n'+function('return 42'),'E_SCOPE')
    bad('validated_updated_record_loses_type',boxed+function('return Box { value: value.value.value }','Validated of Box by acceptable','wrong','value of Validated of Box by acceptable')+function('return 42'))
    return c.cases


def vocabulary_cases() -> List[SourceCase]:
    c=Cases(); team=record('Team',[('ids','List of Int')]); selector=function('return team.ids','List of Int','administrators','for team of Team')
    declarations=team+selector+'noun team names Team\nmembers administrators of Team use administrators\n'
    for spelling,yes,no in [('at least',3,2),('at most',3,4),('exactly',3,2),('more than',4,3),('fewer than',2,3)]:
        rule='A valid team must have '+spelling+' 3 administrators\n'
        for amount,expected in [(yes,True),(no,False)]:
            values='['+', '.join(['1']*amount)+']'
            c.good('sentence_'+spelling.replace(' ','_')+'_'+str(amount),declarations+rule+function('return Team { ids: '+values+' } satisfies valid team','Bool'),BOOL(expected)+'\n',('R033','R034'))
    c.good('sentence_zero_threshold',declarations+'A valid team must have at least 0 administrators\n'+function('return Team { ids: [] } satisfies valid team','Bool'),'true\n')
    c.good('sentence_counts_list_occurrences',declarations+'A valid team must have at least 3 administrators\n'+function('return Team { ids: [1,1,1] } satisfies valid team','Bool'),'true\n')
    c.good('sentence_declarations_can_follow_functions',team+selector+function('return Team { ids: [1,2,3] } satisfies valid team','Bool')+'A valid team must have at least 3 administrators\nnoun team names Team\nmembers administrators of Team use administrators\n','true\n')
    large='rule large for Int =\n  it > 1\n'
    for name,rule,cases in [
        ('only_qualified','A valid team must have only large administrators',[('[2, 3]',True),('[2, 1]',False),('[]',True)]),
        ('no_qualified','A valid team must have no large administrators',[('[1, 0]',True),('[1, 2]',False),('[]',True)]),
        ('no_unqualified','A valid team must have no administrators',[('[]',True),('[1]',False)]),
        ('qualified_count','A valid team must have at least 2 large administrators',[('[2, 3, 1]',True),('[2, 1, 1]',False)]),
        ('percentage','A valid team must have at least 50% large administrators',[('[2, 1]',True),('[2, 1, 1]',False)]),
        ('begins_with_an','An ordinary team must have at least 1 large administrators',[('[2]',True),('[1]',False)])]:
        for index,(values,expected) in enumerate(cases):
            subject=rule.split(' must ')[0].split(' ',1)[1]
            c.good('sentence_'+name+'_'+str(index),declarations+large+rule+'\n'+function('return Team { ids: '+values+' } satisfies '+subject,'Bool'),BOOL(expected)+'\n',('R034',))
    c.bad('sentence_missing_noun',team+selector+'A valid team must have at least 3 administrators\n'+function('return 42'),'E_VOCABULARY')
    c.bad('sentence_missing_members',team+'noun team names Team\nA valid team must have at least 3 administrators\n'+function('return 42'),'E_VOCABULARY')
    c.bad('sentence_members_wrong_selector',team+'noun team names Team\nmembers administrators of Team use missing\n'+function('return 42'),'E_VOCABULARY')
    c.bad('sentence_members_effectful',team+selector.replace('ret List of Int =','ret List of Int requires [Console] =')+'noun team names Team\nmembers administrators of Team use administrators\n'+function('return 42'),'E_VOCABULARY')
    c.bad('sentence_members_wrong_result',team+function('return 1','Int','count','for team of Team')+'noun team names Team\nmembers administrators of Team use count\n'+function('return 42'),'E_VOCABULARY')
    c.bad('sentence_duplicate_noun',declarations+'noun team names Team\n'+function('return 42'),'E_VOCABULARY')
    c.bad('sentence_duplicate_members',declarations+'members administrators of Team use administrators\n'+function('return 42'),'E_VOCABULARY')
    c.bad('sentence_requires_qualifier',declarations+'A team must have at least 3 administrators\n'+function('return 42'),'E_VOCABULARY')
    c.bad('sentence_requires_constant_count',declarations+'A valid team must have at least count administrators\n'+function('return 42'),'E_TYPE')
    c.bad('sentence_count_negative',declarations+'A valid team must have at least (-1) administrators\n'+function('return 42'),'E_TYPE')
    c.bad('sentence_no_implicit_singularization',declarations+'A valid teams must have at least 3 administrators\n'+function('return 42'),'E_VOCABULARY')
    return c.cases


def quantifier_cases() -> List[SourceCase]:
    c=Cases()
    for carrier in ['list','set']:
        for mode in ['all','any','none']:
            for label,values in [('empty',[]),('yes',[True,True]),('no',[False,False]),('mixed',[True,False])]:
                value='['+', '.join(BOOL(x) for x in values)+']'
                setup='let values as List of Bool be '+value if carrier=='list' else 'let values be a set of Bool with '+value
                expected=all(values) if mode=='all' else any(values) if mode=='any' else not any(values)
                c.good('quantifier_'+carrier+'_'+mode+'_'+label,function(setup+'\nreturn '+mode+' values as flag satisfy flag','Bool'),BOOL(expected)+'\n',('R036',))
    bound_ops={'at least':lambda a,b:a>=b,'at most':lambda a,b:a<=b,'exactly':lambda a,b:a==b,'more than':lambda a,b:a>b,'fewer than':lambda a,b:a<b}
    for bound,comparison in bound_ops.items():
        for threshold in [0,1,2,3,5]:
            expr=bound+' '+str(threshold)+' of [true, false, true, false] as flag satisfy flag'
            c.good('count_'+bound.replace(' ','_')+'_'+str(threshold),function('return '+expr,'Bool'),BOOL(comparison(2,threshold))+'\n',('R037',))
        for percent in ['0','25','50','66.666666666666666666666666666666666666','75','100']:
            threshold=Fraction(percent)/100
            expr=bound+' '+percent+'% of [true, false, true] as flag satisfy flag'
            expected=comparison(threshold.denominator*2,threshold.numerator*3)
            c.good('percent_'+bound.replace(' ','_')+'_'+percent.replace('.','_'),function('return '+expr,'Bool'),BOOL(expected)+'\n',('R037',))
        c.good('percent_empty_'+bound.replace(' ','_'),function('let values as List of Bool be []\nreturn '+bound+' 0% of values as flag satisfy flag','Bool'),'false\n',('R037',))
    c.good('count_huge_threshold',function('return at least '+str(10**80)+' of [1,2] as value satisfy value > 0','Bool'),'false\n',('R037',))
    c.good('count_dynamic_nat',function('let needed be call size(of: [1,2])\nreturn at least needed of [1,0,2] as value satisfy value > 0','Bool'),'true\n')
    c.good('count_dynamic_parenthesized',function('return exactly (call size(of: [1,2])) of [1,0,2] as value satisfy value > 0','Bool'),'true\n')
    c.good('count_set_deduplicates',function('let values be a set of Int with [1,1,2]\nreturn exactly 2 of values as value satisfy value > 0','Bool'),'true\n')
    for values,expected in [([],False),([True,False],False),([True,False,True],True),([False,False,True],False)]:
        text='['+', '.join(BOOL(value) for value in values)+']'
        c.good('most_'+str(len(values))+'_'+str(sum(values)),function('let flags as List of Bool be '+text+'\nreturn most of flags as flag satisfy flag','Bool'),BOOL(expected)+'\n')
    c.good('quantifier_nested_subjects',function('return all [[1,2],[3]] as row satisfy any row as value satisfy it > 0','Bool'),'true\n')
    c.good('quantifier_conjunction_extent',function('return all [1,2] as value satisfy value > 0 and value < 2','Bool'),'false\n')
    c.good('quantifier_composed_parentheses',function('return (all [1,2] as value satisfy value > 0) and (none [0] as value satisfy value > 0)','Bool'),'true\n')
    c.good('quantifier_outer_subject_restored',function('let ok be all [1,2] as value satisfy it > 0\nreturn it','Int','original','outer of Int')+function('return call original(outer: 42)'),'42\n')
    for name,expr,code in [
        ('nonbool_predicate','all [1,2] as value satisfy value','E_TYPE'),
        ('outcome_predicate','all [1,2] as value satisfy (perfect with true)','E_TYPE'),
        ('bad_carrier','all 42 as value satisfy true','E_TYPE'),
        ('over100','at least 100.000001% of [true] as flag satisfy flag','E_RANGE'),
        ('negative_count','at least (-1) of [true] as flag satisfy flag','E_TYPE'),
    ]:
        c.bad('quantifier_'+name,function('return '+expr,'Bool'),code,('R036','R037'))
    c.bad('quantifier_dynamic_int_is_not_nat',function('let needed be 2\nreturn at least needed of [true,true] as flag satisfy flag','Bool'))
    c.bad('quantifier_binder_does_not_escape',function('let ok be all [1,2] as value satisfy true\nreturn value'),'E_SCOPE')
    effect=function('return value > 0','Bool','noisy','value of Int').replace('ret Bool =','ret Bool requires [Console] =')
    c.bad('quantifier_callback_pure',effect+function('return all [1,2] as value satisfy call noisy(value: value)','Bool'),'E_EFFECT')
    c.bad('quantifier_propagation_boundary',function('return perfect with (all [1] as value satisfy ((perfect with value)? > 0))','Outcome of Bool because String'),'E_EXIT_TARGET')
    return c.cases


def query_cases() -> List[SourceCase]:
    c=Cases()
    c.good('query_filter_keeps_order',function('return '+query('[3,1,0,2,-1]','item','keep those where item > 0'),'List of Int'),'[3, 1, 2]\n')
    c.good('query_map_changes_type',function('return '+query('[0,1,2]','item','then transform each to item > 0 as flag'),'List of Bool'),'[false, true, true]\n')
    c.good('query_empty_map',function('let values as List of Int be []\nreturn '+query('values','item','then transform each to item > 0 as flag'),'List of Bool'),'[]\n')
    c.good('query_subject_each_stage',function('return '+query('[1,2]','item','then transform each to it + 1 as next_item','then transform each to it * 2 as number'),'List of Int'),'[4, 6]\n')
    c.good('query_outer_subject_restored',function('let selected be '+query('[1,2]','item','then transform each to it + 1 as next_item')+'\nreturn it','Int','keep outer','outer of Int')+function('return call keep outer(outer: 42)'),'42\n')
    c.good('query_outer_context_remains_named',function('let extra be 40\nreturn '+query('[1,2]','item','then transform each to item + extra as number'),'List of Int'),'[41, 42]\n')
    for direction,expected in [('ascending','[1, 2, 2, 3]\n'),('descending','[3, 2, 2, 1]\n')]:
        c.good('query_sort_'+direction,function('return '+query('[3,2,1,2]','item','then sort by item '+direction),'List of Int'),expected)
    rows='[(2,"first"),(1,"low"),(2,"second"),(2,"third")]'
    for direction,expected in [('ascending','["low", "first", "second", "third"]\n'),('descending','["first", "second", "third", "low"]\n')]:
        c.good('query_sort_stable_'+direction,function('return '+query(rows,'row','then sort by row.left '+direction,'then transform each to row.right as name'),'List of String'),expected)
    c.good('query_unique_first_representative',function('return '+query('[(2,"first"),(1,"low"),(2,"second")]','row','then unique by row.left','then transform each to row.right as name'),'List of String'),'["first", "low"]\n')
    c.good('query_unique_structural_key',function('return '+query('[(a set of Int with [1,2],10),(a set of Int with [2,1],20)]','row','then unique by row.left','then transform each to row.right as number'),'List of Int'),'[10]\n')
    for count,expected in [(0,'[]\n'),(1,'[3]\n'),(2,'[3, 2]\n'),(10,'[3, 2, 1]\n')]:
        c.good('query_take_'+str(count),function('return '+query('[3,2,1]','item','then take first '+str(count)),'List of Int'),expected)
    c.good('query_dynamic_take',function('let count be call size(of: [0,0])\nreturn '+query('[3,2,1]','item','then take first count'),'List of Int'),'[3, 2]\n')
    c.good('query_group_first_occurrence',function('return '+query('["B","A","B","C","A"]','item','then group by item as bucket','then transform each to bucket.key as name'),'List of String'),'["B", "A", "C"]\n')
    c.good('query_group_items_in_source_order',function('return '+query('[(2,10),(1,20),(2,30),(1,40)]','item','then group by item.left as bucket','then transform each to bucket.items as rows'),'List of (List of (Pair of Int and Int))'),'[[(2, 10), (2, 30)], [(1, 20), (1, 40)]]\n')
    c.good('query_group_structural_nested_key',function('return '+query('[([1,2],10),([1,2],20),([2,1],30)]','item','then group by item.left as bucket','then transform each to call size(of: bucket.items) as amount'),'List of Nat'),'[2, 1]\n')
    c.good('query_group_empty',function('let values as List of String be []\nreturn '+query('values','item','then group by item as bucket','then transform each to bucket.key as name'),'List of String'),'[]\n')
    for empty,values in [(False,'[1,2,3]'),(True,'[]')]:
        setup='let values as List of Int be '+values+'\n'
        c.good('query_count_'+str(empty),function(setup+'return '+query('values','item','then calculate count'),'Nat'),('0' if empty else '3')+'\n')
        for operation,typ,expected in [('sum','Int','0' if empty else '6'),('average','Option of Number','absent' if empty else 'present(2)'),('minimum','Option of Int','absent' if empty else 'present(1)'),('maximum','Option of Int','absent' if empty else 'present(3)')]:
            c.good('query_'+operation+'_'+str(empty),function(setup+'return '+query('values','item','then calculate '+operation+' of item'),typ),expected+'\n')
    c.good('query_sum_exact_number',function('return '+query('[0.1,0.2]','item','then calculate sum of item'),'Number'),'0.3\n')
    c.good('query_average_exact_number',function('return '+query('[0.1,0.2]','item','then calculate average of item'),'Option of Number'),'present(0.15)\n')
    c.good('query_average_exact_int_fraction',function('return '+query('[1,2]','item','then calculate average of item'),'Option of Number'),'present(1.5)\n')
    c.good('query_string_minimum',function('return '+query('["z","a","c"]','item','then calculate minimum of item'),'Option of String'),'present("a")\n')
    c.good('query_enum_maximum','type Level is either\n  Low\n  or Medium\n  or High\n'+function('return '+query('[Medium,Low,High]','item','then calculate maximum of item'),'Option of Level'),'present(Level.High)\n')
    c.good('query_inner_join_duplicates',function('return '+query('[1,1,2]','left','then join with [1,1,3] as right on left is right into related'),'List of (Pair of Int and Int)'),'[(1, 1), (1, 1), (1, 1), (1, 1)]\n',('R042',))
    c.good('query_inner_join_cartesian_order',function('return '+query('[2,1]','left','then join with [4,3] as right on true into related'),'List of (Pair of Int and Int)'),'[(2, 4), (2, 3), (1, 4), (1, 3)]\n')
    c.good('query_left_join_duplicate_and_unmatched',function('return '+query('[2,1,2,3]','left','then left join with [2,2] as right on left is right into related'),'List of (Pair of Int and (Option of Int))'),'[(2, present(2)), (2, present(2)), (1, absent), (2, present(2)), (2, present(2)), (3, absent)]\n')
    for left,right,expected in [('[]','[1]','[]\n'),('[1]','[]','[]\n')]:
        c.good('query_inner_join_empty_'+('left' if left=='[]' else 'right'),function('let lefts as List of Int be '+left+'\nlet rights as List of Int be '+right+'\nreturn '+query('lefts','left','then join with rights as right on true into related'),'List of (Pair of Int and Int)'),expected)
    c.good('query_left_join_empty_right',function('let rights as List of Int be []\nreturn '+query('[1,2]','left','then left join with rights as right on true into related'),'List of (Pair of Int and (Option of Int))'),'[(1, absent), (2, absent)]\n')
    c.good('query_join_then_map',function('return '+query('[1,2]','left','then join with [10,20] as right on true into related','then transform each to related.left + related.right as amount'),'List of Int'),'[11, 21, 12, 22]\n')
    c.good('query_parallel_same_order',function('return '+query('[3,1,2]','item','then transform each to item * 2 as number','then sort by number ascending',parallel=True),'List of Int'),'[2, 4, 6]\n')
    c.good('query_keeps_outcomes',function('return '+query('[0,1,2]','item','then transform each to when item is 0 then (imperfect with "zero") otherwise (perfect with item) as result'),'List of (Outcome of Int because String)'),'[imperfect("zero"), perfect(1), perfect(2)]\n')
    c.good('query_inside_generic_function','def duplicate with any Item(in values of List of Item) ret List of (Pair of Item and Item) =\n  return '+query('values','item','then transform each to (item, item) as pair').replace('\n','\n  ')+'\n'+function('return call duplicate(in: [1,2])','List of (Pair of Int and Int)'),'[(1, 1), (2, 2)]\n')
    cb='Function(value of Int) ret (Int) requires []'
    make=function('let saved be offset\nreturn function(value of Int) ret Int =\n  return value + saved',cb,'make','offset of Int')
    c.good('query_closures_keep_row_captures',make+function('let callbacks be '+query('[40,41]','item','then transform each to call make(offset: item) as callback')+'\nreturn '+query('callbacks','callback','then transform each to call callback(value: 1) as answer'),'List of Int'),'[41, 42]\n')
    c.bad('query_wrong_carrier',function('return '+query('42','item','then calculate count'),'Nat'))
    c.bad('query_unordered_set_requires_view',function('let items be a set of Int with [1,2]\nreturn '+query('items','item','then calculate count'),'Nat'))
    c.bad('query_filter_requires_bool',function('return '+query('[1,2]','item','keep those where item'),'List of Int'))
    c.bad('query_take_requires_nat',function('let amount be 1\nreturn '+query('[1,2]','item','then take first amount'),'List of Int'))
    c.bad('query_take_not_scalar',function('return '+query('[1,2]','item','then take first 1'),'Option of Int'))
    for stage in ['then transform each to old + 1 as fresh','then group by old as fresh','then join with [1] as right on old is right into fresh']:
        c.bad('query_stale_row_'+str(len(c.cases)),function('return '+query('[1,2]','old',stage,'then transform each to old as next_item'),'List of Int'),'E_SCOPE')
    c.bad('query_stale_right_row',function('return '+query('[1]','left','then join with [1] as right on true into pair','then transform each to right as value'),'List of Int'),'E_SCOPE')
    c.bad('query_right_source_cannot_see_left',function('return '+query('[[1],[2]]','left','then join with left as right on true into pair'),'List of (Pair of (List of Int) and Int)'),'E_SCOPE')
    c.bad('query_take_threshold_cannot_see_row',function('return '+query('[1]','item','then take first item'),'List of Int'),'E_SCOPE')
    c.bad('query_stage_after_count',function('return '+query('[1]','item','then calculate count','then take first 1'),'Nat'),'E_QUERY_TERMINAL')
    c.bad('query_stage_after_sum',function('return '+query('[1]','item','then calculate sum of item','then transform each to item as value'),'List of Int'),'E_QUERY_TERMINAL')
    effect=function('return value','Int','noisy','value of Int').replace('ret Int =','ret Int requires [Console] =')
    c.bad('query_callbacks_pure',effect+function('return '+query('[1]','item','then transform each to call noisy(value: item) as value'),'List of Int'),'E_EFFECT')
    c.bad('query_guard_requires_bool',function('return '+query('[1]','left','then join with [1] as right on left into pair'),'List of (Pair of Int and Int)'))
    c.bad('query_propagation_stays_in_callback',function('let rows be '+query('[1]','item','then transform each to (perfect with item)? as value')+'\nreturn perfect with rows','Outcome of (List of Int) because String'),'E_EXIT_TARGET')
    c.bad('query_sort_key_requires_order',record('Box',[('value','Int')])+function('return '+query('[Box { value: 1 }]','item','then sort by item ascending'),'List of Box'))
    c.bad('query_group_key_function_has_no_equality',function('return value','Int','identity','value of Int')+function('return '+query('[1]','item','then group by (function identity) as bucket','then transform each to bucket.items as items'),'List of (List of Int)'))
    c.bad('query_sum_record_requires_projection',record('Box',[('value','Int')])+function('return '+query('[Box { value: 1 }]','item','then calculate sum of item'),'Int'))
    return c.cases


def carrier_cases() -> List[SourceCase]:
    c=Cases(); good,bad=c.good,c.bad
    sets={'empty':('[]','[]\n'),'distinct':('[3,1,2]','[1, 2, 3]\n'),'duplicates':('[3,1,3,2,1]','[1, 2, 3]\n')}
    for label,(values,expected) in sets.items():
        good('set_ordered_'+label,function('return call ordered values(in: a set of Int with '+values+')','List of Int'),expected,('R015','R039'))
    good('set_unique_values',function('return call ordered values(in: call unique values(in: [3,3,1,2]))','List of Int'),'[1, 2, 3]\n')
    good('set_equality_is_unordered',function('return (a set of Int with [1,2,2]) is (a set of Int with [2,1])','Bool'),'true\n')
    good('set_equality_checks_members',function('return (a set of Int with [1,2]) is (a set of Int with [2,3])','Bool'),'false\n')
    good('set_size_counts_distinct',function('return call size(of: a set of Int with [1,1,2])','Nat'),'2\n')
    good('set_nested_sets_equality',function('let first be a set of Int with [1,2]\nlet second be a set of Int with [2,1]\nreturn call size(of: a set of (Set of Int) with [first,second])','Nat'),'1\n')
    good('set_nested_list_keys',function('return call size(of: a set of (List of Int) with [[1,2],[1,2],[2,1]])','Nat'),'2\n')
    good('set_record_values',record('Box',[('value','Int')])+function('return call size(of: a set of Box with [Box { value: 1 }, Box { value: 1 }])','Nat'),'1\n')
    good('set_contains_nested_values',function('return call contains(value: [1,2], in: a set of (List of Int) with [[1,2],[3]])','Bool'),'true\n')
    good('set_contains_absent',function('return call contains(value: 3, in: a set of Int with [1,2])','Bool'),'false\n')
    for name,operation,expected in [('union','combined sets(left: lefts, right: rights)','[1, 2, 3]\n'),('intersection','shared values(left: lefts, right: rights)','[2]\n'),('difference','excluding values(from: lefts, in: rights)','[1]\n')]:
        good('set_'+name,function('let lefts be a set of Int with [2,1,1]\nlet rights be a set of Int with [3,2]\nreturn call ordered values(in: call '+operation+')','List of Int'),expected)
    good('set_closure_capture',function('let saved be a set of Int with [1,42]\nlet check be function(value of Int) ret Bool =\n  return call contains(value: value, in: saved)\nreturn call check(value: 42)','Bool'),'true\n')
    good('dictionary_last_duplicate_value',function('let values be a dictionary of Int to String with {1: "old", 2: "kept", 1: "new"}\nreturn call ordered entries(in: values)','List of (Pair of Int and String)'),'[(1, "new"), (2, "kept")]\n')
    good('dictionary_empty_ordered',function('return call ordered entries(in: a dictionary of Int to String with {})','List of (Pair of Int and String)'),'[]\n')
    good('dictionary_size_unique_keys',function('return call size(of: a dictionary of Int to String with {1:"a",1:"b",2:"c"})','Nat'),'2\n')
    good('dictionary_equal_ignores_insertion_order',function('return (a dictionary of Int to String with {1:"a",2:"b"}) is (a dictionary of Int to String with {2:"b",1:"a"})','Bool'),'true\n')
    good('dictionary_equality_checks_values',function('return (a dictionary of Int to String with {1:"a"}) is (a dictionary of Int to String with {1:"b"})','Bool'),'false\n')
    good('dictionary_structural_set_keys',function('let table be a dictionary of (Set of Int) to Int with {(a set of Int with [1,2]): 10, (a set of Int with [2,1]): 42}\nreturn extract value for (a set of Int with [1,2]) from table','Option of Int'),'present(42)\n')
    good('dictionary_structural_record_keys',record('Key',[('part','List of Int')])+function('let table be a dictionary of Key to String with {Key { part: [1,2] }: "old", Key { part: [1,2] }: "new"}\nreturn extract value for (Key { part: [1,2] }) from table','Option of String'),'present("new")\n')
    good('dictionary_optional_payload_preserved',function('let table be a dictionary of Int to (Option of Int) with {1: absent}\nreturn extract value for 1 from table','Option of (Option of Int)'),'present(absent)\n')
    good('dictionary_missing_key',function('let table be a dictionary of Int to String with {1:"a"}\nreturn extract value for 42 from table','Option of String'),'absent\n')
    good('dictionary_checked_unique',function('return '+match('call checked dictionary(in: [(2,"b"),(1,"a")])',[('is perfect with values','yield call ordered entries(in: values)'),('is imperfect with reason','yield []')]),'List of (Pair of Int and String)'),'[(1, "a"), (2, "b")]\n')
    good('dictionary_checked_first_duplicate',function('return '+match('call checked dictionary(in: [(2,"a"),(1,"b"),(2,"c"),(1,"d")])',[('is perfect with values','yield 0'),('is imperfect with reason','yield reason.key')])),'2\n')
    good('dictionary_ordered_unicode_keys',function('return call ordered entries(in: a dictionary of String to Int with {"é":1,"z":2,"a":3})','List of (Pair of String and Int)'),'[("a", 3), ("z", 2), ("é", 1)]\n')
    good('dictionary_function_payload_can_be_selected',function('return value+1','Int','advance','value of Int')+function('let table be a dictionary of Int to (Function(value of Int) ret (Int) requires []) with {1: function advance}\nreturn '+match('extract value for 1 from table',[('is present with callback','yield call callback(value: 41)'),('is absent','yield 0')])),'42\n')
    callback=function('return value','Int','identity','value of Int')
    bad('set_function_elements_rejected',callback+function('let values be a set of (Function(value of Int) ret (Int) requires []) with [function identity]\nreturn 42'))
    bad('set_wrong_element_type',function('let values be a set of Int with ["1"]\nreturn 42'))
    bad('dictionary_wrong_value_type',function('let values be a dictionary of Int to String with {1: 42}\nreturn 42'))
    bad('dictionary_wrong_key_type',function('let values be a dictionary of Int to String with {"1": "a"}\nreturn 42'))
    bad('dictionary_key_requires_equality',callback+function('let values be a dictionary of (Function(value of Int) ret (Int) requires []) to Int with {function identity: 1}\nreturn 42'))
    bad('dictionary_function_payload_disables_equality',callback+function('let values be a dictionary of Int to (Function(value of Int) ret (Int) requires []) with {1: function identity}\nreturn values is values','Bool'))
    bad('set_ordered_view_requires_order',function('return call ordered values(in: a set of (List of Int) with [[1,2]])','List of (List of Int)'))
    bad('dictionary_ordered_keys_require_order',function('return call ordered entries(in: a dictionary of (List of Int) to Int with {[1,2]: 42})','List of (Pair of (List of Int) and Int)'))
    bad('dictionary_extract_wrong_key',function('let values be a dictionary of Int to String with {1:"a"}\nreturn extract value for "1" from values','Option of String'))
    bad('set_literal_not_list',function('return a set of Int with [1,2]','List of Int'))
    return c.cases


def extraction_cases() -> List[SourceCase]:
    c=Cases()
    declarations=record('Leaf',[('value','Option of Int')])+record('Middle',[('leaf','Option of Leaf')])+record('Root',[('middle','Option of Middle')])
    for name,subject,expected in [
        ('present','Root { middle: present with Middle { leaf: present with Leaf { value: present with 42 } } }','present(42)\n'),
        ('outer_absent','Root { middle: absent }','absent\n'),
        ('middle_absent','Root { middle: present with Middle { leaf: absent } }','absent\n'),
        ('leaf_absent','Root { middle: present with Middle { leaf: present with Leaf { value: absent } } }','absent\n'),
    ]:
        c.good('path_optional_'+name,declarations+function('let root be '+subject+'\nreturn extract path "middle.leaf.value" from root','Option of Int'),expected,('R045',))
    nested=record('Value',[('number','Option of (Option of Int)')])
    for name,value,expected in [('present','present with present with 42','present(42)\n'),('inside_absent','present with absent','absent\n'),('absent','absent','absent\n')]:
        c.good('path_final_nested_option_'+name,nested+function('let value be Value { number: '+value+' }\nreturn extract path "number" from value','Option of Int'),expected)
    c.good('path_nonoptional_record',record('Value',[('number','Int')])+function('let value be Value { number: 42 }\nreturn extract path "number" from value','Option of Int'),'present(42)\n')
    c.good('path_generic_record','type Box with any Item has\n  value of Item\n'+function('let value be Box { value: 42 }\nreturn extract path "value" from value','Option of Int'),'present(42)\n')
    c.good('path_optional_root',record('Value',[('number','Int')])+function('let value as Option of Value be present with Value { number: 42 }\nreturn extract path "number" from value','Option of Int'),'present(42)\n')
    for path in ['missing','middle.missing','middle.leaf.missing','middle..value','']:
        c.bad('path_invalid_'+path.replace('.','_'),declarations+function('let root be Root { middle: absent }\nreturn extract path "'+path+'" from root','Option of Int'),'E_TYPE',('R045',))
    c.bad('path_leaf_type_preserved',record('Value',[('number','String')])+function('let value be Value { number: "42" }\nreturn extract path "number" from value','Option of Int'))
    c.bad('path_optional_not_plain_value',record('Value',[('number','Int')])+function('let value be Value { number: 42 }\nreturn extract path "number" from value'))
    return c.cases


def cross_feature_cases() -> List[SourceCase]:
    c=Cases()
    c.good('text_literal_plain_content',function('return call plain text(from: text"ready")','String'),'ready\n')
    c.good('text_rule_subject','rule ready for Text =\n  (call plain text(from: it)) is "ready"\n'+function('return text"ready" satisfies ready','Bool'),'true\n')
    c.bad('text_and_string_remain_distinct',function('return text"ready"','String'))
    c.bad('text_opaque_constructor',function('return Text { content: "ready" }','Text'))
    c.bad('query_stale_outer_row_name_stays_hidden',function('let old be 100\nreturn '+query('[1]','old','then transform each to old+1 as fresh','then transform each to old as final'),'List of Int'),'E_SCOPE')
    c.bad('query_stale_outer_join_name_stays_hidden',function('let right be 100\nreturn '+query('[1]','left','then join with [1] as right on true into paired','then transform each to right as final'),'List of Int'),'E_SCOPE')
    reason='type Failure is either\n  Threshold\n  or Collection\n  or First\n  or Second\n'
    threshold=function('return imperfect with Failure.Threshold','Outcome of Nat because Failure','threshold')
    collection=function('return imperfect with Failure.Collection','Outcome of (List of Bool) because Failure','collection')
    c.good('count_threshold_propagates_before_population',reason+threshold+collection+function('let accepted be at least (call threshold()?) of (call collection()?) as flag satisfy flag\nreturn perfect with accepted','Outcome of Bool because Failure'),'imperfect(Failure.Threshold)\n')
    c.good('dictionary_entries_evaluate_key_before_value',reason+function('let table be a dictionary of Int to Int with {((imperfect with Failure.First)?): ((imperfect with Failure.Second)?)}\nreturn perfect with table','Outcome of (Dictionary of Int to Int) because Failure'),'imperfect(Failure.First)\n')
    c.good('set_elements_evaluate_before_deduplication',reason+function('let set be a set of Int with [1,1,((imperfect with Failure.First)?)]\nreturn perfect with set','Outcome of (Set of Int) because Failure'),'imperfect(Failure.First)\n')
    c.good('query_source_can_propagate_locally',reason+function('let rows be from ((imperfect with Failure.Collection)?) as row\n  then transform each to row+1 as value\nreturn perfect with rows','Outcome of (List of Int) because Failure'),'imperfect(Failure.Collection)\n')
    c.good('assessment_forwarded_into_pair',POSITIVE+function('let review be 42 should satisfy positive\nlet retained be (review,0)\nreturn retained.left.value'),'42\n')
    c.bad('assessment_guard_partial_consumption',POSITIVE+function('let review be amount should satisfy positive\nreturn when flag\n  is true where review.value > 0 then\n    yield 42\n  otherwise\n    yield 0','Int','choose','amount of Int, flag of Bool')+function('return call choose(amount:42,flag:false)'),'E_UNCONSUMED_RESULT')
    c.good('assessment_irrefutable_guard_consumes',POSITIVE+function('let review be 0 should satisfy positive\nreturn when false\n  is anything where review.value > 0 then\n    yield 42\n  otherwise\n    yield 0'),'0\n')
    return c.cases


def all_cases() -> List[SourceCase]:
    from narrative_tree_cases import dynamic_tree_cases
    from narrative_advanced_cases import advanced_cases
    return canonical_cases()+rule_cases()+vocabulary_cases()+quantifier_cases()+query_cases()+carrier_cases()+extraction_cases()+cross_feature_cases()+dynamic_tree_cases()+advanced_cases()
