"""Check published syntax bindings without deriving expectations from runtime output."""
from __future__ import annotations

REQUIRED_OPERATIONS = {
    'instant': ['nanoseconds'], 'duration': ['nanoseconds'],
    'elapsed': ['from','to'], 'add duration': ['to','duration'],
    'make series': ['events'], 'window events': ['in','from','until'],
    'recent events': ['in','duration','reference'], 'civil time': ['value'],
    'calendar advance': ['from','by','using'],
    'new cell': ['value','using'], 'read cell': ['from'], 'write cell': ['to','value'],
    'open stream': ['using'], 'next item': ['from'], 'close stream': ['stream'],
    'open file stream': ['from','using'], 'read file': ['from','using'],
    'save file': ['content','to','using'], 'replace file': ['content','to','expected','using'],
    'round number': ['value','places','mode'], 'round with receipt': ['value','places','mode'],
    'approximate': ['value'], 'approximate add': ['left','right'],
    'approximately equal': ['left','right','tolerance'], 'encode utf8': ['from'],
    'decode utf8': ['from'], 'path': ['value'], 'collect perfect': ['in'], 'partition outcomes': ['in'],
}
REQUIRED_FIELDS = {
    'WriteReceipt': ['path','byte_count','content_hash','persistence','atomic'],
    'RoundingReceipt': ['original','rounded'], 'Event': ['at','sequence','value'],
    'Series': ['events'], 'SourceAdapter': ['items'], 'Indexed': ['index','value'],
    'BatchIssues': ['issues'], 'PartitionedOutcomes': ['perfect','imperfect'],
    'SequentialReport': ['completed','failure','remaining'],
    'CalendarContext': ['version','calendar','zone','gap','overlap','month_end'],
    'CalendarPeriod': ['months','days','nanoseconds'],
    'GapPolicy': ['Reject','Earlier','Later'], 'OverlapPolicy': ['Reject','Earlier','Later'],
    'MonthEndPolicy': ['Reject','Constrain'],
}


def verify_contract(contract):
    operations={item['name']: item for item in contract['operations']}
    types={item['name']: item for item in contract['types']}
    problems=[]
    for name,labels in REQUIRED_OPERATIONS.items():
        actual=[p[0] for p in operations.get(name,{}).get('parameters',[])]
        if actual!=labels: problems.append('operation binding changed: '+name)
    for name,fields in REQUIRED_FIELDS.items():
        actual=[p[0] for p in types.get(name,{}).get('fields',[])]
        if actual!=fields: problems.append('type binding changed: '+name)
    if 'jiff-tzdb-0.1.8' not in '\n'.join(contract.get('notes',[])):
        problems.append('pinned calendar version is absent or changed')
    return problems
