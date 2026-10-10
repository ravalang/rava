"""Producer-specific validation for complete integrated qualification evidence."""
from __future__ import annotations
import hashlib,json,math,re

SCHEMAS={'counts','checks','programs','persistence'}

def success_state(row,required=False):
    if not isinstance(row,dict):raise ValueError('case record must be an object')
    if 'status'in row and row['status']!='passed':raise ValueError('unfinished or failed case')
    for key in ('success','passed'):
        if key in row and row[key]is not True:raise ValueError('contradictory case success')
    if required and row.get('status')!='passed'and row.get('passed')is not True:raise ValueError('case completion missing')

def unique_rows(rows,key,required=False):
    if not isinstance(rows,list):raise ValueError('case records missing')
    seen=set()
    for row in rows:
        success_state(row,required)
        name=row.get(key)
        if not isinstance(name,str)or not name or name in seen:raise ValueError('missing or duplicate case identity')
        seen.add(name)
    return rows

def process(row):
    if not isinstance(row,dict):raise ValueError('process record missing')
    if type(row.get('returncode'))is not int or row['returncode']!=0:raise ValueError('process did not exit successfully')
    if row.get('timed_out')is not False or row.get('output_limited')is not False or row.get('output_utf8_valid')is not True or row.get('launch_error')is not None:raise ValueError('process completion invalid')
    if not isinstance(row.get('command'),list)or not row['command']or any(not isinstance(x,str)for x in row['command']):raise ValueError('process command missing')
    if not isinstance(row.get('stdout'),str)or row.get('stderr')!='':raise ValueError('process output invalid')
    duration=row.get('duration_seconds')
    if not isinstance(duration,(int,float))or isinstance(duration,bool)or not math.isfinite(duration)or duration<0:raise ValueError('process timing invalid')
    return row

def reference(row,expected):
    if not isinstance(row,dict)or row.get('success')is not True or row.get('engine')!='reference'or row.get('output')!=expected:raise ValueError('reference result differs')

def commands(rows,length):
    if not isinstance(rows,list)or len(rows)!=length:raise ValueError('process matrix incomplete')
    for row in rows:process(row)
    return rows

def programs(data):
    sources=unique_rows(data.get('results'),'source')
    packages=unique_rows(data.get('package_examples'),'name')
    runtimes=unique_rows(data.get('runtime_examples'),'name')
    if any(type(data.get(key))is not int for key in ('checked','executed_native_and_reference','package_programs','total_programs')):raise ValueError('documented count types invalid')
    if data.get('checked')!=len(sources)or data.get('executed_native_and_reference')!=len(sources)or data.get('package_programs')!=len(packages):raise ValueError('documented group counts differ')
    for row in sources:
        expected=row.get('expected')
        if not isinstance(expected,str):raise ValueError('expected output missing')
        process(row.get('check'));native=process(row.get('native'))
        if 'check'not in row['check']['command']or 'run'not in native['command']or native['stdout']!=expected:raise ValueError('documented native/check mismatch')
        reference(row.get('reference'),expected)
    for row in packages:
        checks=commands(row.get('checks'),5);expected=row.get('expected')
        if not isinstance(expected,str)or checks[1]['stdout']!=expected:raise ValueError('package native result differs')
        for record,command in zip(checks,['check','run','reference','lock','check']):
            if command not in record['command']:raise ValueError('package process phase missing')
        reference(json.loads(checks[2]['stdout']),expected)
    for row in runtimes:
        expected=row.get('expected');checks=row.get('checks')
        if not isinstance(expected,str)or not isinstance(checks,list):raise ValueError('runtime case missing')
        if checks and 'command'in checks[0]:
            checks=commands(checks,3)
            for record,command in zip(checks,['check','run','reference']):
                if command not in record['command']:raise ValueError('runtime process phase missing')
            if checks[1]['stdout']!=expected:raise ValueError('runtime native output differs')
            reference(json.loads(checks[2]['stdout']),expected)
        else:
            if len(checks)!=2 or {r.get('mode')for r in checks if isinstance(r,dict)}!={'native','reference'}:raise ValueError('runtime engine matrix incomplete')
            for engine in checks:
                execution=process(engine.get('execution'))
                if engine['mode']=='native':
                    process(engine.get('build'))
                    if execution['stdout']!=expected:raise ValueError('resource native output differs')
                    artifact=engine.get('binary',{})
                    if not re.fullmatch('[0-9a-f]{64}',artifact.get('sha256',''))or artifact.get('bytes',0)<=0 or artifact.get('format')not in('ELF64-AArch64','Mach-O-arm64'):raise ValueError('runtime native artifact missing')
                else:reference(json.loads(execution['stdout']),expected)
    return len(sources)+len(packages)+len(runtimes)

def persistence(data):
    rows=commands(data.get('processes'),5)
    for row,command in zip(rows[:3],['check','build','reference']):
        if command not in row['command']:raise ValueError('persistence phase missing')
    content=data.get('rendered_html')
    if not isinstance(content,str):raise ValueError('rendered content missing')
    encoded=content.encode();digest=hashlib.sha256(encoded).hexdigest()
    if data.get('content_sha256')!=digest or data.get('content_bytes')!=len(encoded):raise ValueError('persisted content identity differs')
    receipt=data.get('receipt')
    if not isinstance(receipt,str)or rows[2]['stdout']!=receipt or rows[3]['stdout']!=receipt:raise ValueError('native/reference receipts differ')
    if not receipt.startswith('perfect(WriteReceipt {')or f'byte_count: {len(encoded)},'not in receipt or digest not in receipt or 'persistence: Persistence.Durable, atomic: true'not in receipt:raise ValueError('durable receipt invalid')
    collision='imperfect(FileWriteIssue.AlreadyExists)\n'
    if rows[4]['stdout']!=collision or data.get('create_only_result')!=collision:raise ValueError('create-only collision differs')
    return 1

def validate_report(data,stage):
    if not isinstance(data,dict):raise ValueError('result must be an object')
    if 'success'in data and data['success']is not True:raise ValueError('result reports failure')
    if 'status'in data and data['status']!='passed':raise ValueError('result is unfinished or failed')
    if data.get('success')is not True and data.get('status')!='passed':raise ValueError('completion signal missing')
    schema=stage['schema']
    if schema not in SCHEMAS:raise ValueError('unknown result schema')
    if schema in ('counts','persistence'):
        counts=data.get('counts')
        if not isinstance(counts,dict)or any(type(n)is not int or n<0 for n in counts.values()):raise ValueError('result counts invalid')
        if any(n for k,n in counts.items()if k!='passed'):raise ValueError('failed, skipped or pending results')
        passed=counts.get('passed',0)
        if schema=='counts':
            rows=unique_rows(data.get('results'),'name',True)
            if len(rows)!=passed:raise ValueError('case records differ from summary count')
        elif persistence(data)!=passed:raise ValueError('persistence count differs')
    elif schema=='checks':
        rows=unique_rows(data.get('results'),'name',True);passed=data.get('passed')
        if type(data.get('checks'))is not int or data.get('checks')!=passed or len(rows)!=passed:raise ValueError('source checks incomplete')
    else:
        passed=programs(data)
        if data.get('total_programs')!=passed:raise ValueError('documented program total differs')
    if type(passed)is not int or passed!=stage['expected_passed']or passed<=0:raise ValueError('case count differs from fixed manifest: '+str(passed))
    return {'passed':passed,'failed':0,'skipped':0}
