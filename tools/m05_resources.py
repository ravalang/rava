"""Source-level affine ownership and capability/cell scenarios for design20."""
from __future__ import annotations
from dataclasses import dataclass, replace
from typing import Tuple
from m05_cases import Case, function, outcome_bool, string
from m05_temporal import unwrap

STREAM = 'Stream of (Int, StreamIssue)'
ALL_EFFECTS = 'FileRead, FileWrite, Network, Clock, Random, Console, State, Task'
OPEN = unwrap('stream','call open stream(using: SourceAdapter { items: [10, 20] })')
CLOSE = unwrap('closed','call close stream(stream: stream)')


@dataclass(frozen=True)
class ResourceCase:
    case: Case
    grants: Tuple[str, ...] = ()
    fixture: str = 'standard'
    expected_file: str = ''
    expected_content: bytes = b''
    preserve_existing: bool = True
    persistence: str = 'written'
    maximum: int = 1048576
    # Launch failure has a separate exact diagnostic binding.
    launch_diagnostic: str = ''
    environment: Tuple[Tuple[str, str], ...] = ()
    no_launch_manifest: bool = False
    modes: Tuple[str, ...] = ('reference', 'native')


def stream_cases():
    cases=[]
    def good(name,body,header=''):
        cases.append(Case('stream_'+name,header+function(body,effects='FileRead, State'),rules=('R052','R056')))
    def bad(name,body,header=''):
        cases.append(Case('stream_'+name,header+function(body,effects='FileRead, State'),None,
                          rules=('R052','R056'),diagnostic_key='resource'))
    # Pull failure is retained and inspected after close, avoiding an unaccounted early exit.
    body=OPEN+'let first be call next item(from: stream)\nlet second be call next item(from: stream)\n'
    body+='let end be call next item(from: stream)\nlet closed be call close stream(stream: stream)\n'
    body+='let first_ok be first is (perfect with present with 10)\nlet second_ok be second is (perfect with present with 20)\n'
    body+='let end_ok be end is (perfect with absent)\nlet closed_ok be closed is (perfect with ())\nreturn first_ok and second_ok and end_ok and closed_ok'
    good('success_end_close',body)
    good('empty_end','let items as List of Int be []\n'+unwrap('stream','call open stream(using: SourceAdapter { items: items })')+
         'let end be call next item(from: stream)\nlet closed be call close stream(stream: stream)\n'
         'let end_ok be end is (perfect with absent)\nlet closed_ok be closed is (perfect with ())\nreturn end_ok and closed_ok')
    consume=function('return call close stream(stream: stream)','Outcome of Unit because CloseIssue','consume',
                     'stream of '+STREAM,'FileRead, State')
    good('forward_consumption',OPEN+unwrap('done','call consume(stream: stream)')+'return true',consume)
    forwarding=function('return stream',STREAM,'forward','stream of '+STREAM)
    good('return_owner',OPEN+'let moved be call forward(stream: stream)\n'+
         unwrap('closed','call close stream(stream: moved)')+'return true',forwarding)
    for name,body in (
        ('leak',OPEN+'return true'),
        ('double_close',OPEN+CLOSE+CLOSE.replace('let closed be','let closed_again be')+'return true'),
        ('pull_after_close',OPEN+CLOSE+unwrap('next','call next item(from: stream)')+'return true'),
        ('double_move',OPEN+'let moved be stream\nlet again be stream\n'+CLOSE+'return true'),
        ('branch_leak',OPEN+'when true\n  is true then\n    return true\n  is false then\n    '+
         'yield ()\n'+CLOSE+'return true'),
        ('reusable_capture',OPEN+'let callback be function() ret Outcome of Unit because CloseIssue requires [FileRead, State] =\n'
         '  return call close stream(stream: stream)\n'+unwrap('closed','call callback()')+'return true'),
        ('set_rejected',OPEN+'let values be a set of ('+STREAM+') with [stream]\nreturn true'),
        ('comparison_rejected',OPEN+'let same be stream is stream\n'+CLOSE+'return same'),
        ('duplicate_pair',OPEN+'let pair be (stream, stream)\nreturn true'),
        ('unconsumed_outcome','let opened be call open stream(using: SourceAdapter { items: [1] })\nreturn true'),
        ('early_return',OPEN+'return true\n'),
    ):
        bad(name,body)
    box='type Box has\n  resource of '+STREAM+'\n'
    good('record_consumption',OPEN+'let box be Box { resource: stream }\n'+
         unwrap('closed','call close stream(stream: box.resource)')+'return true',box)
    bad('repeated_field',OPEN+'let box be Box { resource: stream }\n'+
        unwrap('first','call close stream(stream: box.resource)')+
        unwrap('second','call close stream(stream: box.resource)')+'return true',box)
    for control in ('skip','stop'):
        bad(control+'_leak','for each item in [1, 2]\n'+''.join('  '+line+'\n' for line in (OPEN+control).splitlines())+'return true')
        good(control+'_closed','for each item in [1, 2]\n'+''.join('  '+line+'\n' for line in (OPEN+CLOSE+control).splitlines())+'return true')
    exact_codes = {'stream_set_rejected': 'E_TYPE',
                   'stream_comparison_rejected': 'E_TYPE',
                   'stream_unconsumed_outcome': 'E_UNCONSUMED_RESULT'}
    cases = [replace(case, diagnostic=exact_codes[case.name], diagnostic_key=None)
             if case.name in exact_codes else case for case in cases]
    cases.append(Case('stream_take_discards_owner', 'def main() ret Bool requires [FileRead, State] =\n  let stream be when call open stream(using: SourceAdapter { items: [10, 20] })\n    is perfect with value then\n      yield value\n    is imperfect with reason then\n      return false\n  let owners be [stream]\n  let selected be from owners as owner\n    then take first 0\n  for each owner in selected\n    when call close stream(stream: owner)\n      is perfect with done then\n        yield ()\n      is imperfect with reason then\n        yield ()\n  return true\n', None, rules=('R052','R056'), diagnostic_key='resource'))
    return cases


def cell_cases():
    cases=[]
    def add(name,body,header='',environment=()):
        case=Case('cell_'+name,header+function(body,parameters='using authority of State',effects='State'),rules=('R049','R053'))
        cases.append(ResourceCase(case,('using=state',),environment=environment))
    add('named_closure_update','let cell be call new cell(value: 40, using: authority)\n'
        'let update be function(amount of Int) ret Int requires [State] =\n'
        '  let old be call read cell(from: cell)\n'
        '  perform call write cell(to: cell, value: old + amount)\n'
        '  return call read cell(from: cell)\n'
        'let first be call update(amount: 1)\nlet second be call update(amount: 1)\n'
        'return first is 41 and second is 42 and call read cell(from: cell) is 42')
    box='type Box has\n  values of List of Int\n'
    add('nested_aggregate','let cell be call new cell(value: Box { values: [1, 2] }, using: authority)\n'
        'perform call write cell(to: cell, value: Box { values: [40, 2] })\n'
        'let value be call read cell(from: cell)\nreturn call total(in: value.values) is 42',box)
    add('replacement_bounded','let cell be call new cell(value: Box { values: [0] }, using: authority)\n'
        'let result be repeat with state be 0\n'
        '  when state\n    is 2000 then\n      finish with state\n    otherwise\n'
        '      perform call write cell(to: cell, value: Box { values: [state, 42] })\n'
        '      next with state + 1\n'
        'let value be call read cell(from: cell)\nreturn call total(in: value.values) is 2041',box,
        environment=(('RAVA_MAX_VALUES','512'),))
    add('closure_cycle','let initial be function() ret Int requires [State] =\n  return 0\n'
        'let cell be call new cell(value: initial, using: authority)\n'
        'let cycle be function() ret Int requires [State] =\n'
        '  let retained be call read cell(from: cell)\n  return 42\n'
        'perform call write cell(to: cell, value: cycle)\n'
        'let saved be call read cell(from: cell)\nreturn call saved() is 42')
    # Order is observable through a Cell; the call deliberately reverses parameter labels.
    helper=function('let old be call read cell(from: cell)\nperform call write cell(to: cell, value: old*10+value)\nreturn value',
                    'Int','mark','cell of Cell of (Int), value of Int','State')
    helper+=function('return left+right','Int','sum','left of Int, right of Int')
    add('written_argument_order','let cell be call new cell(value: 0, using: authority)\n'
        'let result be call sum(right: call mark(cell: cell, value: 1), left: call mark(cell: cell, value: 2))\n'
        'return result is 3 and call read cell(from: cell) is 12',helper)
    return cases


def file_cases():
    """Each case runs with fresh roots in every mode; receipt checks include actual bytes."""
    import hashlib
    cases=[]
    payload='Olá, independent M05!\n'
    transformed=payload+'transformed\n'
    file_effects='FileRead, FileWrite'
    parameters='reading reader of FileRead, writing writer of FileWrite'
    def add(name,body,grants=('reading=input','writing=output'),**kwargs):
        cases.append(ResourceCase(Case('file_'+name,function(body,parameters=parameters,effects=file_effects),
                                       rules=('R054','R056','R067')),grants,**kwargs))
    source=unwrap('source','call path(value: "nested/input.txt")')
    source+=unwrap('bytes','call read file(from: source, using: reader)')
    source+=unwrap('text','call decode utf8(from: bytes)')
    source+='let transformed be call concatenate(left: text, right: "transformed\\n")\n'
    content='call encode utf8(from: transformed)'
    for persistence in ('written','durable','accepted'):
        body=source+unwrap('target','call path(value: "nested/./saved.txt")')
        body+=unwrap('receipt','call save file(content: '+content+', to: target, using: writer)')
        body+='let expected_count be '+__import__('m05_temporal').natural(len(transformed.encode()))+'\n'
        body+='return receipt.path is target and receipt.byte_count is expected_count and receipt.content_hash is '+string(hashlib.sha256(transformed.encode()).hexdigest())
        # Accepted is a minimum request; Written or Durable are valid stronger receipts.
        allowed=['Accepted','Written','Durable'] if persistence=='accepted' else ['Written','Durable'] if persistence=='written' else ['Durable']
        body+=' and ('+' or '.join('receipt.persistence is Persistence.'+p for p in allowed)+') and receipt.atomic'
        add('transform_'+persistence,body,expected_file='nested/saved.txt',expected_content=transformed.encode(),persistence=persistence)
    sentinel=b'preserve-existing\x00\xff\n'
    base=unwrap('target','call path(value: "existing")')
    for name,operation,expected_hash,issue in (
        ('create_collision','save file',None,'AlreadyExists'),
        ('replace_conflict','replace file','0'*64,'Conflict'),
        ('replace_matching','replace file',hashlib.sha256(sentinel).hexdigest(),None),
    ):
        expr='call '+operation+'(content: call encode utf8(from: "replacement"), to: target, '
        if expected_hash is not None: expr+='expected: '+string(expected_hash)+', '
        expr+='using: writer)'
        if issue:
            body=base+'return '+outcome_bool(expr,'false','reason is FileWriteIssue.'+issue)
            add(name,body)
        else:
            body=base+unwrap('receipt',expr)+'return receipt.content_hash is '+string(hashlib.sha256(b'replacement').hexdigest())+' and receipt.atomic'
            add(name,body,expected_file='existing',expected_content=b'replacement',preserve_existing=False)
    for name,path,issue,maximum in (
        ('missing','missing','Missing',1048576),('read_limit','over-limit','TooLarge',256),
        ('symlink','escape',None,1048576),('parent_symlink','escape-dir/sentinel',None,1048576),
        ('fifo','fifo',None,1048576),
    ):
        body=unwrap('path','call path(value: '+string(path)+')')
        body+='return '+outcome_bool('call read file(from: path, using: reader)','false','reason is FileReadIssue.'+issue if issue else 'true')
        add(name,body,maximum=maximum)
    body=unwrap('path','call path(value: "malformed.bin")')+unwrap('bytes','call read file(from: path, using: reader)')
    body+='return '+outcome_bool('call decode utf8(from: bytes)','false','reason is DecodeIssue.MalformedUtf8')
    add('malformed_utf8',body)
    body=unwrap('path','call path(value: "nested/too-large")')
    body+='return '+outcome_bool('call save file(content: call encode utf8(from: '+string('x'*257)+'), to: path, using: writer)',
                               'false','reason is FileWriteIssue.TooLarge')
    add('write_limit',body,maximum=256)
    # Launch selection errors are bound when coordinator publishes exact diagnostics.
    simple=source+'return text is '+string(payload)
    for name,grants in (('absent',()),('mismatched',('reading=output','writing=input')),
                        ('duplicate',('reading=input','reading=input','writing=output')),
                        ('unknown',('reading=missing','writing=output'))):
        add('grant_'+name,simple,grants=grants,launch_diagnostic='grant_'+name)
    from dataclasses import replace
    no_authority=cases[0]
    cases.append(replace(no_authority,case=replace(no_authority.case,name='file_binary_no_auto_authority'),
                         no_launch_manifest=True,modes=('native',),launch_diagnostic='grant_no_manifest',
                         expected_file='',expected_content=b''))
    return cases


def lifecycle_cases():
    cases=[]
    def emit(name,body,negative=False,header='',result='Bool',output='true\n'):
        cases.append(Case('lifecycle_'+name,header+function(body,result,effects='FileRead, State'),
                          None if negative else output,rules=('R052','R056'),
                          diagnostic_key='resource' if negative else None))
    for cleanup in (False,True):
        stem='closed' if cleanup else 'leak'
        for control in ('next','finish'):
            inside=OPEN+(CLOSE if cleanup else '')
            inside+= 'next with state + 1' if control=='next' else 'finish with true'
            if control=='next':
                inside='when state\n  is 2 then\n    finish with true\n  otherwise\n'+''.join('    '+line+'\n' for line in inside.splitlines())
            body='return repeat with state be 0\n'+''.join('  '+line+'\n' for line in inside.splitlines())
            emit(control+'_'+stem,body,not cleanup)
    emit('branch_both_close',OPEN+'when true\n  is true then\n'+
         ''.join('    '+line+'\n' for line in (CLOSE+'return true').splitlines())+
         '  is false then\n'+''.join('    '+line+'\n' for line in (CLOSE+'return false').splitlines()))
    # Move a pair/list into a pattern. Guards may observe ordinary data while the
    # successful arm receives the resource; failed guards must retain ownership.
    emit('pair_pattern',OPEN+'let pair be (42, stream)\nreturn when pair\n  is (number, owner) then\n'+
         ''.join('    '+line+'\n' for line in (unwrap('done','call close stream(stream: owner)')+'yield number is 42').splitlines()))
    emit('pair_guard_fallthrough',OPEN+'let pair be (42, stream)\nreturn when pair\n'
         '  is (number, owner) where number < 0 then\n'+
         ''.join('    '+line+'\n' for line in (unwrap('done','call close stream(stream: owner)')+'yield false').splitlines())+
         '  is (number, owner) then\n'+''.join('    '+line+'\n' for line in
         (unwrap('done','call close stream(stream: owner)')+'yield number is 42').splitlines()))
    emit('list_consumption',OPEN+'let owners be [stream]\nfor each owner in owners\n'+
         ''.join('  '+line+'\n' for line in ('when call close stream(stream: owner)\n  is perfect with done then\n    yield ()\n  is imperfect with reason then\n    yield ()').splitlines())+'return true')
    owned='type Owned is either\n  Owner with '+STREAM+'\n  or Empty\n'
    emit('variant_consumption',OPEN+'let owned be Owned.Owner with stream\nreturn when owned\n'
         '  is Owned.Owner with owner then\n'+''.join('    '+line+'\n' for line in
         (unwrap('done','call close stream(stream: owner)')+'yield true').splitlines())+
         '  is Owned.Empty then\n    yield false',header=owned)
    emit('list_alias',OPEN+'let owners be [stream]\nlet copied be owners\n'
         'for each owner in owners\n'+''.join('  '+line+'\n' for line in
         unwrap('done','call close stream(stream: owner)').splitlines())+'return true',True)
    # Propagation before cleanup loses a live owner even if the particular fixture
    # is perfect; the checker must account for the imperfect path.
    issue='type Issue is either\n  Bad\n'
    helper=function('return imperfect with Issue.Bad','Outcome of Int because Issue','fail')
    opened=('let stream be when call open stream(using: SourceAdapter { items: [1] })\n'
            '  is perfect with value then\n    yield value\n'
            '  is imperfect with reason then\n    return imperfect with Issue.Bad\n')
    close=('let closed be when call close stream(stream: stream)\n  is perfect with value then\n    yield value\n'
           '  is imperfect with reason then\n    return imperfect with Issue.Bad\n')
    for cleanup in (False,True):
        body=opened+(close if cleanup else '')+'let value be call fail()?\n'
        body+=('' if cleanup else close)+'return perfect with value'
        emit('propagation_'+('closed' if cleanup else 'leak'),body,not cleanup,issue+helper,
             'Outcome of Int because Issue','imperfect(Issue.Bad)\n')
    return cases


def effect_cases():
    cases=[]
    def bad(name,source):
        cases.append(Case('cell_effect_'+name,source,None,rules=('R049','R053'),diagnostic_key='effect'))
    helper=function('return call read cell(from: cell) > 0','Bool','inspect','cell of Cell of (Int)','State')
    bad('rule',helper+'rule positive for Cell of (Int) =\n  call inspect(cell: it)\n'+function('return true'))
    body=('return when 1\n  is anything where call read cell(from: cell) > 0 then\n    yield true\n'
          '  otherwise\n    yield false')
    bad('guard',function(body,parameters='cell of Cell of (Int)',effects='State') )
    from narrative_cases import query
    body='let rows be '+query('[1, 2]','item','then transform each to call read cell(from: cell) as value')+'\nreturn true'
    bad('query',function(body,parameters='cell of Cell of (Int)',effects='State'))
    return cases


def compound_cases():
    cases=[]
    # Batch effects are observable through a Cell. The negative item is attempted
    # once; its suffix is retained without invoking the callback.
    header='type Issue is either\n  Bad with Int\n'
    body='let log be call new cell(value: 0, using: authority)\n'
    body+='let process be function(item of Int) ret Outcome of Int because Issue requires [State] =\n'
    body+='  let previous be call read cell(from: log)\n  perform call write cell(to: log, value: previous*10+item)\n'
    body+='  return when item is 3 then (imperfect with Issue.Bad with item) otherwise (perfect with item*2)\n'
    body+='let report be call process until imperfect(in: [1, 2, 3, 4, 5], using: process)\n'
    body+='return report.completed is [2, 4] and report.remaining is [4, 5] and call read cell(from: log) is 123'
    cases.append(ResourceCase(Case('compound_batch_cell_order_suffix',header+function(body,
        parameters='using authority of State',effects=ALL_EFFECTS),rules=('R049','R053')),('using=state',)))
    # A finite file stream is consumed even when a pull is imperfect. Its successful
    # chunks are decoded and concatenated, then checked after consuming close.
    body=unwrap('path','call path(value: "ascii.txt")')
    body+=unwrap('stream','call open file stream(from: path, using: reader)')
    body+='let result be repeat with state be ""\n  let next be call next item(from: stream)\n'
    body+='  when next\n    is imperfect with reason then\n      finish with "interrupted"\n'
    body+='    is perfect with item then\n      when item\n        is absent then\n          finish with state\n'
    body+='        is present with bytes then\n          when call decode utf8(from: bytes)\n'
    body+='            is perfect with text then\n              next with call concatenate(left: state, right: text)\n'
    body+='            is imperfect with reason then\n              finish with "malformed"\n'
    body+=unwrap('closed','call close stream(stream: stream)')
    body+='return result is "independent stream bytes\\n"'
    # ASCII input remains valid UTF-8 under every possible byte-chunk boundary.
    cases.append(ResourceCase(Case('compound_file_stream_close',function(body,
        parameters='reading reader of FileRead',effects='FileRead, State'),rules=('R052','R054','R056')),('reading=input',)))
    return cases
