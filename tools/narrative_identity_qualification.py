#!/usr/bin/env python3
"""Rule fingerprint dependency and nested violation presentation checks."""
from __future__ import annotations
import argparse
from dataclasses import dataclass
from pathlib import Path
import re
import sys
import tempfile
from typing import List, Optional, Sequence
from control_qualification import function, match
from native_qualification import Qualification, SEED
from narrative_cases import PROFILE


@dataclass(frozen=True)
class FingerprintCase:
    name: str
    source: str
    family: str
    relation: str


def fingerprint_cases()->List[FingerprintCase]:
    def fingerprint(rule,declarations,subject='0',typ='Int'):
        return declarations+function('return '+match(subject+' must satisfy '+rule,[
            ('is perfect with checked','yield "unexpected-success"'),
            ('is imperfect with reason','yield reason.rule_fingerprint')]),'String')
    base='rule positive for Int =\n  it > 0\n'
    helper='def positive value(value of Int) ret Bool =\n  return value > 0\nrule acceptable for Int =\n  call positive value(value: it)\n'
    transitive='def inner(value of Int) ret Bool =\n  return value > 0\ndef outer(value of Int) ret Bool =\n  return call inner(value: value)\nrule accepted for Int =\n  call outer(value: it)\n'
    noun='type Team has\n  ids of List of Int\ndef administrators(for team of Team) ret List of Int =\n  return team.ids\nnoun team names Team\nmembers administrators of Team use administrators\nA valid team must have at least 3 administrators\n'
    unrelated='def unused(value of Int) ret Int =\n  return value + 100\n'
    return [
        FingerprintCase('identity_base',fingerprint('positive',base),'simple','baseline'),
        FingerprintCase('identity_repeated_build',fingerprint('positive',base),'simple','same'),
        FingerprintCase('identity_layout_ignored',fingerprint('positive','# added comment\nrule positive for Int =\n    it   >    0 # predicate\n'),'simple','same'),
        FingerprintCase('identity_unrelated_declaration_ignored',fingerprint('positive',unrelated+base),'simple','same'),
        FingerprintCase('identity_changed_body',fingerprint('positive',base.replace('it > 0','it > 1')),'simple','different'),
        FingerprintCase('identity_changed_rule_name',fingerprint('greater',base.replace('positive','greater')),'simple','different'),
        FingerprintCase('identity_helper_base',fingerprint('acceptable',helper),'helper','baseline'),
        FingerprintCase('identity_helper_dependency_changes',fingerprint('acceptable',helper.replace('value > 0','value > 1')),'helper','different'),
        FingerprintCase('identity_helper_order_ignored',fingerprint('acceptable','rule acceptable for Int =\n  call positive value(value: it)\ndef positive value(value of Int) ret Bool =\n  return value > 0\n'),'helper','same'),
        FingerprintCase('identity_transitive_base',fingerprint('accepted',transitive),'transitive','baseline'),
        FingerprintCase('identity_transitive_dependency_changes',fingerprint('accepted',transitive.replace('value > 0','value > 1')),'transitive','different'),
        FingerprintCase('identity_vocabulary_base',fingerprint('valid team',noun,'(Team { ids: [] })','Team'),'vocabulary','baseline'),
        FingerprintCase('identity_selector_dependency_changes',fingerprint('valid team',noun.replace('return team.ids','return call concatenate lists(left: team.ids, right: [1])'),'(Team { ids: [] })','Team'),'vocabulary','different'),
    ]


def privacy_cases():
    secret='RAVA_PRIVATE_SUBJECT_9746'
    rule='rule empty secret for String =\n  it is ""\n'
    result='Outcome of (Validated of String by empty secret) because RuleViolation of (String)'
    failed='"'+secret+'" must satisfy empty secret'
    return [
        ('violation_direct_redaction',rule+function('return '+failed,result),secret,'empty secret'),
        ('violation_list_redaction',rule+function('return ['+failed+']','List of ('+result+')'),secret,'empty secret'),
        ('violation_pair_redaction',rule+function('return ('+failed+', 42)','Pair of ('+result+') and Int'),secret,'empty secret'),
        ('violation_record_redaction',rule+'type Envelope has\n  result of '+result+'\n'+function('return Envelope { result: '+failed+' }','Envelope'),secret,'empty secret'),
    ]


class IdentityQualification(Qualification):
    def execute_source(self,name,source):
        path,_=self.new_source(source.encode());results=[]
        check=self.invoke(['check',path]);results.append(check);problem=self.process_problem(check)
        native=reference=None
        if not problem:
            native=self.invoke(['run',path]);results.append(native);problem=self.process_problem(native)
        if not problem:
            reference=self.invoke(['reference',path]);results.append(reference);problem=self.process_problem(reference)
        if not problem and (native.stdout!=reference.stdout or native.stderr or reference.stderr):problem='native and reference value presentation differ'
        return results,problem,'' if native is None else native.stdout

    def run(self):
        baselines={}
        with tempfile.TemporaryDirectory(prefix='rava rule identity ') as folder:
            self.root=Path(folder)
            for case in fingerprint_cases():
                processes,problem,output=self.execute_source(case.name,case.source)
                if not problem and not re.fullmatch(r'[0-9a-f]{64}\n',output):problem='fingerprint must render as SHA-256 lowercase hex'
                if not problem:
                    if case.relation=='baseline':baselines[case.family]=output
                    elif case.family not in baselines:problem='fingerprint family baseline did not complete'
                    elif (output==baselines[case.family])!=(case.relation=='same'):problem='fingerprint did not follow '+case.relation+' dependency relation'
                self.record(case.name,not problem,category='rule_fingerprint',processes=processes,problem=problem,source=case.source.encode(),rules=('R031','R032','R034'))
            for name,source,secret,rule in privacy_cases():
                processes,problem,output=self.execute_source(name,source)
                if not problem and (secret in output or rule not in output):problem='violation rendering must retain rule identity and omit the subject'
                self.record(name,not problem,category='rule_reporting',processes=processes,problem=problem,source=source.encode(),rules=('R032',))
        return self.write_report()


def main(arguments:Optional[Sequence[str]]=None)->int:
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ['compiler','runtime','report']:parser.add_argument('--'+name,type=Path,required=True)
    parser.add_argument('--timeout',type=float,default=90)
    options=parser.parse_args(arguments)
    if options.timeout<=0:parser.error('timeout must be positive')
    runner=IdentityQualification(options.compiler,options.runtime,options.report,profile=PROFILE,generated=0,malformed=0,seed=SEED,timeout=options.timeout)
    try:report=runner.run()
    except (ValueError,OSError) as error:print(str(error),file=sys.stderr);return 2
    print(report['counts']);return 0 if report['success'] else 1


if __name__=='__main__':sys.exit(main())
