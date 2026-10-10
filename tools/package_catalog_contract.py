"""Canonical primitive names and explicit labels from LIBRARY.md."""
from __future__ import annotations
from pathlib import Path
import re
from typing import Dict,Optional,Tuple

# None means the prose names the operation but supplies no complete label list.
# Signatures are checked only where the source document defines them explicitly.
CANONICAL_OPERATIONS: Dict[str,Optional[Tuple[str,...]]] = {
    'as number':('value',), 'as natural':('value',), 'as integer':('value',), 'index':('value',),
    'position':('value',), 'as index':('value',), 'as position':('value',),
    'size':('of',), 'unique values':('in',), 'ordered values':('in',),
    'ordered entries':('in',), 'append':('value','to'),
    'concatenate':('left','right'), 'concatenate lists':('left','right'),
    'total':('in',), 'average':('in',), 'minimum':('in',), 'maximum':('in',),
    'checked dictionary':('in',), 'combined sets':('left','right'),
    'shared values':('left','right'), 'excluding values':('from','in'),
    'contains':('value','in'), 'combine assessments':('first','second'),
    'round number':('value','places','mode'), 'round with receipt':None,
    'approximate':('value',), 'approximate add':('left','right'),
    'approximately equal':None,
    'map outcomes':('in','using'), 'process sequentially':('in','using'),
    'collect perfect':('in',), 'partition outcomes':None,
    'process until imperfect':None,
    'compile selector':('source',), 'select nodes':('in','using'),
    'select one':('in','using'), 'decode node':('as','from'),
    'replace one':('in','using','with'),
    'now':('using',), 'elapsed':('from','to'),
    'add duration':('to','duration'), 'calendar advance':('from','by','using'),
    'make series':('events',), 'window events':('in','from','until'),
    'recent events':('in','duration','reference'),
    'open stream':None, 'next item':('from',), 'close stream':('stream',),
    'path':('value',), 'read file':('from','using'),
    'make plain text':('from',), 'make text':('content','language','annotations','provenance'),
    'compose text':('first','second','policy'),
    'encode utf8':('from',), 'plain text':('from',), 'decode utf8':('from',),
    'decode audio':('from',), 'audio info':('from',), 'audio bytes':('from',),
    'confidence':('from',), 'confidence value':('from',), 'save file':('content','to','using'),
    'replace file':None,
    'new cell':('value','using'), 'read cell':('from',), 'write cell':('to','value'),
    'run tasks':('in','maximum','using'), 'run until imperfect':('in','maximum','using'),
    'finite decimal':('value',), 'parse json':('from',),
    'render json':('value',), 'render canonical json':None,
    'parse html':('from',), 'render html':('value',),
    'safe url':('from',), 'safe application url':('from','using'), 'url text':('value',),
    'parse application html':('from','using'), 'parse markdown':('from',),
    'render markdown':('value',), 'markdown to html':('value',),
    'markdown to application html':('value','using'), 'ui text':('from',),
    'ui fragment':('children',), 'ui from html':('value',),
    'ui to html':('value',), 'render ui':('value',),
    'transcribe audio':('from','using'), 'summarize text':('from','using'),
    'recipient':('from',),
    'recipient address':('from',),
    'mail attachment':('name', 'content', 'type'),
    'make email':('subject', 'body', 'html', 'attachments'),
    'email subject':('from',),
    'email text':('from',),
    'email html':('from',),
    'email attachments':('from',),
    'delivery key':('from',),
    'send keyed message':('to', 'content', 'key', 'using'),
    'send message':('to','content','using'),
    'configure speech':None,'configure text':None,'configure mail':None,
}

SUPPORTED_M03_NAMES = {
    'as number','as natural','as integer','index','position','as index','as position','size',
    'unique values','ordered values','ordered entries','append','concatenate',
    'concatenate lists','total','average','minimum','maximum','checked dictionary',
    'combined sets','shared values','excluding values','contains','combine assessments',
    'plain text','compile selector','select nodes','select one','decode node','replace one',
    'finite decimal',
}

SUPPORTED_M06_MARKUP_NAMES = {'safe url','safe application url','url text','parse html',
    'parse application html','render html','parse markdown','render markdown','markdown to html',
    'markdown to application html','ui text','ui fragment','ui from html','ui to html','render ui'}

SUPPORTED_M06_TASK_NAMES = {'run tasks','run until imperfect'}

SUPPORTED_M06_MAIL_NAMES = {'email text', 'email subject', 'send keyed message', 'recipient address', 'delivery key', 'recipient', 'send message', 'mail attachment', 'make email', 'email html', 'email attachments'}

SUPPORTED_M06_AUDIO_NAMES = {'transcribe audio','summarize text','decode audio','audio info','audio bytes','confidence','confidence value','configure speech','configure text','configure mail'}

SUPPORTED_M06_TEXT_NAMES = {'make plain text', 'make text', 'compose text'}

SUPPORTED_M06_JSON_NAMES = {'parse json', 'render json', 'render canonical json'}

SUPPORTED_M05_NAMES = {
    'round number','round with receipt','approximate','approximate add','approximately equal',
    'collect perfect','partition outcomes','process until imperfect','now','elapsed','add duration',
    'calendar advance','make series','window events','recent events','open stream','next item',
    'close stream','path','read file','encode utf8','decode utf8','save file','replace file',
    'new cell','read cell','write cell',
}
DESIGN_M05_OPERATIONS = {'instant':('nanoseconds',), 'duration':('nanoseconds',),
    'civil time':('value',), 'open file stream':('from','using')}

DEFERRED_EFFECTS = {
    'now':{'Clock'}, 'read file':{'FileRead'}, 'save file':{'FileWrite'},
    'replace file':{'FileWrite'}, 'new cell':{'State'}, 'read cell':{'State'},
    'write cell':{'State'}, 'transcribe audio':{'Network'},
    'summarize text':{'Network'}, 'send message':{'Network'}, 'send keyed message':{'Network'},
}


def source_names(text: str):
    """Names visibly declared in operation-shaped inline-code spans."""
    names=set()
    for literal in re.findall(r'`([^`\n]+)`',text):
        candidate=literal.split('(',1)[0].strip()
        if candidate in CANONICAL_OPERATIONS:names.add(candidate)
    for candidate in re.findall(r'^([a-z][a-z ]+)\([^\n]*\) -> [^\n]+$',text,re.M):
        if candidate in CANONICAL_OPERATIONS:names.add(candidate)
    return names


def validate_catalog_entries(entries: list) -> None:
    """A minimal canonical name inventory independent of compiler implementation."""
    if not isinstance(entries,list):raise ValueError('catalog entries must be a list')
    names=[entry.get('name') for entry in entries if isinstance(entry,dict)]
    if len(names)!=len(entries) or any(not isinstance(name,str) or not name for name in names):raise ValueError('catalog entries require names')
    if len(set(names))!=len(names):raise ValueError('catalog names must be unique')
    missing=sorted(set(CANONICAL_OPERATIONS)-set(names))
    if missing:raise ValueError('catalog is missing canonical operations: '+', '.join(missing))
    for entry in entries:
        if entry['name'].startswith('_'):raise ValueError('compiler-private intrinsic is listed as public')


def validate_catalog_descriptors(entries: list) -> None:
    """Check public descriptors against canonical names, labels and lifecycle rules."""
    validate_catalog_entries(entries)
    supported=SUPPORTED_M03_NAMES|SUPPORTED_M05_NAMES|SUPPORTED_M06_JSON_NAMES|SUPPORTED_M06_TEXT_NAMES|SUPPORTED_M06_MARKUP_NAMES|SUPPORTED_M06_AUDIO_NAMES|SUPPORTED_M06_MAIL_NAMES|SUPPORTED_M06_TASK_NAMES|set(DESIGN_M05_OPERATIONS)|{'map outcomes','process sequentially','validate tree'}
    allowed=set(CANONICAL_OPERATIONS)|set(DESIGN_M05_OPERATIONS)|{'validate tree'}
    for entry in entries:
        name=entry['name']
        if name not in allowed:raise ValueError('unexpected public operation: '+name)
        for field in ['result','ownership','signature_details','diagnostic','milestone']:
            if not isinstance(entry.get(field),str) or not entry[field]:raise ValueError(name+' requires '+field)
        for field in ['authority','constraints']:
            if not isinstance(entry.get(field),str):raise ValueError(name+' requires '+field)
        params=entry.get('parameters')
        if not isinstance(params,list) or any(not isinstance(p,dict) or not isinstance(p.get('label'),str) or not p['label'] or not isinstance(p.get('type'),str) or not p['type'] for p in params):raise ValueError(name+' requires typed labelled parameters')
        labels=tuple(p['label'] for p in params)
        if len(labels)!=len(set(labels)):raise ValueError(name+' has duplicate labels')
        expected=CANONICAL_OPERATIONS.get(name,DESIGN_M05_OPERATIONS.get(name,('value','against')))
        if expected is not None and labels!=expected:raise ValueError(name+' differs from canonical labels')
        effects=entry.get('effects')
        if not isinstance(effects,list) or len(effects)!=len(set(effects)) or not set(effects)<= {'FileRead','FileWrite','Network','Clock','Random','Console','State','Task'}:raise ValueError(name+' has invalid effects')
        if name in DEFERRED_EFFECTS and set(effects)!=DEFERRED_EFFECTS[name]:raise ValueError(name+' differs from canonical effects')
        explicit_effects = {'open stream':{'State'},'next item':{'FileRead','State'},'close stream':{'FileRead','State'},'open file stream':{'FileRead','State'},'process until imperfect':{'FileRead','FileWrite','Network','Clock','Random','Console','State','Task'},'run tasks':{'FileRead','FileWrite','Network','Clock','Random','Console','State','Task'},'run until imperfect':{'FileRead','FileWrite','Network','Clock','Random','Console','State','Task'}}
        if name in explicit_effects and set(effects)!=explicit_effects[name]:raise ValueError(name+' differs from resource effects')
        if entry.get('available') is not (name in supported):raise ValueError(name+' has incorrect availability')
        if entry['available']:
            if entry['milestone'] not in (('M06',) if name in SUPPORTED_M06_JSON_NAMES|SUPPORTED_M06_TEXT_NAMES|SUPPORTED_M06_MARKUP_NAMES|SUPPORTED_M06_AUDIO_NAMES|SUPPORTED_M06_MAIL_NAMES|SUPPORTED_M06_TASK_NAMES else ('M05',) if name in SUPPORTED_M05_NAMES or name in DESIGN_M05_OPERATIONS else ('M02','M03')) or entry['diagnostic']!='E_TYPE':raise ValueError(name+' has incorrect implementation status')
        elif entry['milestone']!='M06' or entry['diagnostic']!='E_UNAVAILABLE':raise ValueError(name+' has incorrect deferred status')
        if name in DEFERRED_EFFECTS and not entry['authority']:raise ValueError(name+' requires explicit authority')
        if name=='close stream' and 'consumes' not in entry['ownership']:raise ValueError('close stream must consume the owner')
        if name=='next item' and 'exclusive' not in entry['ownership']:raise ValueError('next item must borrow exclusively')
