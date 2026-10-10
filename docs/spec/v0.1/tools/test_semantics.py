"""Tests for the Rava specification's executable reference models."""
import itertools
from fractions import Fraction
import unittest
from semantic_model import *

class Contracts(unittest.TestCase):
    checks=0
    def check(self, condition):
        type(self).checks += 1
        self.assertTrue(condition)
    def test_outcomes_are_not_control(self):
        trace=[]
        answer=pipeline(1,[lambda x:Value(imperfect('Missing')),lambda x:(trace.append(x) or Value(7))],Value)
        self.check(answer==Value(7) and trace==[imperfect('Missing')])
        with self.assertRaises(TypeError):bool(perfect(False))
        with self.assertRaises(TypeError):bool(ABSENT)
    def test_early_return_stops_all_later_stages(self):
        trace=[]
        answer=pipeline(1,[lambda x:Transfer('fn','return',imperfect('Missing')),lambda x:trace.append(x)],lambda x:trace.append('final'))
        self.check(answer==Transfer('fn','return',imperfect('Missing')) and trace==[])
    def test_recovery_continues_with_value(self):
        result=pipeline(imperfect('Missing'),[lambda x:Value(10 if x.tag=='imperfect' else x.payload),lambda x:Value(x+1)],Value)
        self.check(result==Value(11))
    def test_nested_yield_and_return_targets(self):
        self.check(consume(Transfer('arm','yield',5),'arm','yield')==Value(5))
        for target in ('other','fn','pipe'):
            transfer=Transfer(target,'return',9)
            self.check(consume(transfer,'arm','yield')==transfer)
    def test_propagation_algebra(self):
        for n in range(-30,31):
            self.check(propagation(perfect(n),'fn')==Value(n))
            self.check(propagation(imperfect(n),'fn')==Transfer('fn','return',imperfect(n)))
        with self.assertRaises(TypeError):propagation(ABSENT,'fn')
    def test_reason_type_identity_and_boundaries(self):
        self.check(check_propagation(out_type(INT,STRING),out_type(BOOL,STRING))==INT)
        for ty in (BOOL,option_type(INT),out_type(INT,BOOL)):
            with self.assertRaises(TypeError):check_propagation(ty,out_type(INT,STRING))
        for boundary in ('query','rule','predicate'):
            with self.assertRaises(TypeError):check_propagation(out_type(INT,STRING),out_type(INT,STRING),boundary=boundary)
    def test_local_branch_type_join(self):
        for ts in ((INT,INT),(INT,NEVER),(NEVER,INT),(INT,NEVER,INT)):
            self.check(local_join(ts)==INT)
        self.check(local_join((NEVER,NEVER))==NEVER)
        for other in (STRING,BOOL,option_type(INT),out_type(INT,STRING)):
            with self.assertRaises(TypeError):local_join((INT,other))
    def test_labels_and_evaluation_order(self):
        self.check(check_call({'left':INT,'right':INT},[('right',INT),('left',INT)])==('right','left'))
        for args in ([('left',INT)],[('left',INT),('left',INT)],[('left',INT),('x',INT)],[('left',STRING),('right',INT)]):
            with self.assertRaises(TypeError):check_call({'left':INT,'right':INT},args)
    def test_effects_do_not_grant_authority(self):
        g=Grant('FileRead','approved')
        self.check(not authorize('FileRead',[],g,'approved'))
        self.check(not authorize('FileRead',['FileRead'],g,'other'))
        self.check(authorize('FileRead',['FileRead'],g,'approved'))
        self.check(not effects_allowed(['Network'],[]))
        self.check(effects_allowed([],['Network']))
    def test_finite_exhaustiveness(self):
        self.check(check_closed_match(['present','absent'],[('present',False),('absent',False)]))
        self.check(check_closed_match(['a','b'],[('a',True),('*',False)]))
        for arms in ([('present',False)],[('present',True),('absent',False)],[('*',False),('present',False)]):
            with self.assertRaises(TypeError):check_closed_match(['present','absent'],arms)
    def test_quantifiers_exhaustive_truth_tables(self):
        for size in range(9):
            for flags in itertools.product((False,True),repeat=size):
                for unordered in (False,True):
                    self.check(quantify('all',flags,lambda x:x,unordered=unordered)==all(flags))
                    self.check(quantify('any',flags,lambda x:x,unordered=unordered)==any(flags))
                    self.check(quantify('none',flags,lambda x:x,unordered=unordered)==(not any(flags)))
    def test_quantifiers_only_accept_bool(self):
        for result in (1,0,None,perfect(False),ABSENT):
            with self.assertRaises(TypeError):quantify('all',[1],lambda x:result)
    def test_short_circuit_and_unordered_full_evaluation(self):
        for kind,flags,expected in [('all',[False,True],1),('any',[True,False],1),('none',[True,False],1)]:
            visits=[]
            quantify(kind,flags,lambda x:visits.append(x) or x)
            self.check(len(visits)==expected)
            visits=[]
            quantify(kind,flags,lambda x:visits.append(x) or x,unordered=True)
            self.check(len(visits)==2)
    def test_count_thresholds(self):
        operations={'at least':lambda x,n:x>=n,'at most':lambda x,n:x<=n,'exactly':lambda x,n:x==n,'more than':lambda x,n:x>n,'fewer than':lambda x,n:x<n}
        for size in range(12):
            for k in range(size+1):
                flags=[True]*k+[False]*(size-k)
                for threshold in range(14):
                    for name,op in operations.items():
                        self.check(counted(name,threshold,flags,lambda x:x)==op(k,threshold))
        with self.assertRaises(TypeError):counted('at least',-1,[],lambda x:x)
    def test_proportions_exact_and_empty(self):
        operations={'at least':lambda a,b:a>=b,'at most':lambda a,b:a<=b,'exactly':lambda a,b:a==b,'more than':lambda a,b:a>b,'fewer than':lambda a,b:a<b}
        fractions=[Fraction(0),Fraction(1,10),Fraction(1,3),Fraction(1,2),Fraction(3,4),Fraction(1)]
        for size in range(30):
            for k in range(size+1):
                flags=[True]*k+[False]*(size-k)
                for f in fractions:
                    for name,op in operations.items():
                        expected=False if size==0 else op(Fraction(k,size),f)
                        self.check(proportional(name,f,flags,lambda x:x)==expected)
        self.check(not proportional('exactly',Fraction(1,2),[True,False,False],lambda x:x))
        self.check(proportional('at least',Fraction(3,4),[True]*3+[False],lambda x:x))
        with self.assertRaises(ValueError):proportional('at least',Fraction(125,100),[],lambda x:x)
    def test_counted_predicates_are_not_short_circuited(self):
        seen=[]
        self.check(counted('at least',0,[1,2,3],lambda x:seen.append(x) or True))
        self.check(seen==[1,2,3])
    def test_exact_arithmetic_and_zero(self):
        self.check(Fraction('0.1')+Fraction('0.2')==Fraction('0.3'))
        self.check(divide(1,3)==perfect(Fraction(1,3)))
        self.check(divide(1,0)==imperfect('DivisionByZero'))
        self.check((2**1000+1)-2**1000==1)
        with self.assertRaises(TypeError):divide(1,Fraction(2))
    def test_first_versus_take(self):
        for size in range(10):
            xs=list(range(size))
            self.check(isinstance(take(xs,1),list))
            self.check(first(xs)==(present(0) if size else ABSENT))
            self.check(len(take(xs,1))==min(1,size))
    def test_aggregate_boundaries(self):
        self.check(average([])==ABSENT)
        self.check(average([1,2])==present(Fraction(3,2)))
        self.check(sum([])==0)
        with self.assertRaises(TypeError):average([1,Fraction(1,2)])
    def test_group_order_and_unhashable_keys(self):
        data=[('b',1),('a',2),('b',3)]
        self.check(group_by(data,lambda x:x[0])==[('b',[('b',1),('b',3)]),('a',[('a',2)])])
        self.check(group_by([[1],[2],[1]],lambda x:x)==[([1],[[1],[1]]),([2],[[2]])])
    def test_unique_preserves_first(self):
        self.check(unique_by([('x',1),('y',2),('x',3)],lambda x:x[0])==[('x',1),('y',2)])
    def test_join_multiplicity_and_unmatched(self):
        left=[1,2,3];right=[1,1,2]
        self.check(join(left,right,lambda a,b:a==b)==[(1,1),(1,1),(2,2)])
        self.check(join(left,right,lambda a,b:a==b,outer=True)==[(1,present(1)),(1,present(1)),(2,present(2)),(3,ABSENT)])
    def test_dictionary_literal_vs_checked(self):
        pairs=[('a',1),('a',2)]
        self.check(dictionary_literal(pairs)==[('a',2)])
        self.check(checked_dictionary(pairs)==imperfect(('DuplicateKey','a')))
    def test_rule_evidence_and_warning_values(self):
        good=must(3,lambda x:x>0,'positive')
        self.check(good.tag=='perfect' and good.payload.authentic())
        self.check(not Validated(3,'positive',object()).authentic())
        self.check(must(-1,lambda x:x>0,'positive').tag=='imperfect')
        self.check(should(-1,lambda x:x>0,'positive')==Assessment(-1,('positive',)))
        self.check(combine(Assessment(1,('a',)),Assessment(1,('b',)))==perfect(Assessment(1,('a','b'))))
        self.check(combine(Assessment(1,()),Assessment(2,()))==imperfect('DifferentSubjects'))
    def test_distinct_member_identity(self):
        ids=[1,1,2]
        self.check(len(ids)==3 and len(set(ids))==2)
        self.check(not counted('at least',3,set(ids),lambda x:True))
    def test_loop_skip_stop_and_outer_return(self):
        seen=[]
        def body(x,index):
            if x==0:return Transfer('loop','skip')
            if x<0:return Transfer('loop','stop')
            seen.append((x,index));return Value(None)
        self.check(for_each([1,0,2,-1,3],'loop',body)==Value(None))
        self.check(seen==[(1,0),(2,2)])
        self.check(for_each([1,2],'loop',lambda x,i:Transfer('fn','return',x))==Transfer('fn','return',1))
    def test_repeat_targets_and_state(self):
        self.check(repeat(0,'repeat',lambda x:Transfer('repeat','finish',x) if x==20 else Transfer('repeat','next',x+1))==Value(20))
        self.check(repeat(0,'repeat',lambda x:Transfer('fn','return',7))==Transfer('fn','return',7))
        with self.assertRaises(TypeError):repeat(0,'repeat',lambda x:Value(1))
        with self.assertRaises(TypeError):repeat(0,'repeat',lambda x:Transfer('repeat','next','wrong'))
    def test_series_order_duplicates_and_windows(self):
        data=[Event(20,0,'c'),Event(10,1,'b'),Event(10,0,'a')]
        result=series(data)
        self.check(result==perfect([data[2],data[1],data[0]]))
        self.check(series([Event(10,0,'a'),Event(10,0,'b')])==imperfect('DuplicateEventKey'))
        self.check(window(result.payload,10,20)==perfect([data[2],data[1]]))
        self.check(window(result.payload,10,10)==perfect([]))
        self.check(window(result.payload,20,10)==imperfect('ReversedBounds'))
    def test_dynamic_selection_cardinality(self):
        tree={'users':[{'name':'Ana'},{'name':'Bob'}]}
        selector=compile_selector('users > * > name')
        self.check(selector.tag=='perfect')
        self.check(select_nodes(tree,selector.payload)==['Ana','Bob'])
        self.check(select_one(tree,selector.payload)==imperfect(('Ambiguous',2)))
        self.check(select_one(tree,('missing',))==perfect(ABSENT))
        self.check(select_one(tree,('users[0]','name'))==perfect(present('Ana')))
        self.check(compile_selector('users name').tag=='imperfect')
    def test_native_holes_do_not_execute_content(self):
        raw='<script>${secret}</script>'
        self.check(escaped_text_hole(raw)=='&lt;script&gt;${secret}&lt;/script&gt;')
        self.check(finite_decimal(Fraction(1,8)))
        self.check(finite_decimal(Fraction(3,40)))
        self.check(not finite_decimal(Fraction(1,3)))
    def test_persistence_claims(self):
        for requested in ('accepted','written','durable'):
            self.check(receipt_satisfies(requested,requested))
        self.check(not receipt_satisfies('durable','written'))
        self.check(not receipt_satisfies('written','accepted'))
        self.check(receipt_satisfies('written','durable'))
    def test_nested_control_space(self):
        # Exhaust all targets/kinds to ensure an arm consumes only its own Yield.
        targets=['fn','outer_arm','inner_arm','loop','repeat','pipe']
        kinds=['return','yield','next','finish','skip','stop']
        for target,kind in itertools.product(targets,kinds):
            transfer=Transfer(target,kind,123)
            expected=Value(123) if (target,kind)==('inner_arm','yield') else transfer
            self.check(consume(transfer,'inner_arm','yield')==expected)

if __name__=='__main__':unittest.main()
