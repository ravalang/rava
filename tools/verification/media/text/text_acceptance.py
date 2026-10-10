"""Independent structured-Text semantic and package acceptance."""
from __future__ import annotations
import json
from pathlib import Path
import random
import sys
HERE=Path(__file__).resolve().parent
import source_acceptance_driver as runner
from source_acceptance_driver import Case,function,string


def lit(value): return 'TextInline.Literal with '+string(value)
def para(*values): return 'TextBlock.Paragraph with ['+', '.join(values)+']'
def ann(name,value): return 'TextAnnotation { name: '+string(name)+', value: '+string(value)+' }'
def provenance(source,operation,reference=None):
    return 'TextProvenance { source: '+string(source)+', operation: '+string(operation)+', reference: '+('absent' if reference is None else 'present with '+string(reference))+' }'
def make(content='[]',language='und',annotations='[]',provenance='[]'):
    return 'call make text(content: '+content+', language: '+string(language)+', annotations: '+annotations+', provenance: '+provenance+')'
def success(body,project='call plain text(from: document)',ty='String'):
    failed='false' if ty=='Bool' else '"unexpected issue"'
    return 'return when '+body+'\n  is perfect with document then\n    yield '+project+'\n  is imperfect with reason then\n    yield '+failed

def expect_issue(expression,issue):
    return function('return when '+expression+'\n  is perfect with document then\n    yield "unexpected success"\n  is imperfect with reason then\n    yield when reason\n      is TextIssue.'+issue+' then\n        yield "'+issue+'"\n      otherwise\n        yield "unexpected issue"')


def cases(generated=24):
    out=[]
    for name,value in [('empty',''),('ascii','Hello'),('unicode','Olá, Lina! 😀'),('newlines','first\nsecond\r\nthird'),('controls','nul\x00tab\tend'),('literal_templates','${person} <b>text</b> $$')]:
        out.append(Case('plain_'+name,function('return call plain text(from: call make plain text(from: '+string(value)+'))'),value))
        out.append(Case('literal_dynamic_equal_'+name,function('return text'+string(value)+' is call make plain text(from: '+string(value)+')','Bool'),'true'))
    empty=make()
    out.append(Case('empty_content',function(success(empty)),''))
    out.append(Case('empty_distinct_tree',function(success(empty,'document is not text""','Bool'),'Bool'),'true'))
    p=para(lit('first'), 'TextInline.LineBreak', lit('line'))
    out.append(Case('paragraph_and_linebreak',function(success(make('['+p+', '+para(lit('last'))+']'))),'first\nline\n\nlast'))
    out.append(Case('empty_paragraph_retained',function(success(make('['+para(lit('a'))+', '+para()+', '+para(lit('b'))+']'))),'a\n\n\n\nb'))
    span='TextInline.Span with TextSpan { children: ['+lit('styled')+'], annotations: ['+ann('emphasis','true')+'] }'
    out.append(Case('span_projection',function(success(make('['+para(lit('a '),span,lit(' b'))+']'))),'a styled b'))
    inner='TextInline.Span with TextSpan { children: ['+span+'], annotations: ['+ann('strong','yes')+'] }'
    out.append(Case('nested_span_projection',function(success(make('['+para(inner)+']'))),'styled'))
    out.append(Case('section_projection',function(success(make('[TextBlock.Section with text"one", '+para(lit('two'))+', TextBlock.Section with text"three"]'))),'one\n\ntwo\n\nthree'))
    for tag,want in [('und','und'),('PT-ao','pt-ao'),('EN-us','en-us'),('zh-Hant-TW','zh-hant-tw'),('x-My-Tag','x-my-tag'),('i-KLINGON','i-klingon'),('de-CH-1901','de-ch-1901'),('en-US-u-ca-gregory','en-us-u-ca-gregory')]:
        out.append(Case('language_'+tag,function(success(make(language=tag),'document.language')),want))
    metadata='['+ann('tone','friendly')+', '+ann('tone','formal')+']'
    origins='['+provenance('local:notes','compose')+', '+provenance('local:input','read','input-42')+']'
    out.append(Case('metadata_preserved',function(success(make('['+para(lit('Lina'))+']','pt-AO',metadata,origins),'(document.annotations is '+metadata+') and (document.provenance is '+origins+') and (document.language is "pt-ao")','Bool'),'Bool'),'true'))
    out.append(Case('metadata_projection_omits',function(success(make('['+para(lit('content'))+']','en',metadata,origins))),'content'))
    out.append(Case('metadata_affects_equality',function('let first be '+make('['+para(lit('same'))+']','en')+'\nlet second be '+make('['+para(lit('same'))+']','pt')+'\nreturn when first\n  is perfect with left then\n    yield when second\n      is perfect with right then\n        yield left is not right\n      is imperfect with reason then\n        yield false\n  is imperfect with reason then\n    yield when second\n      is perfect with value then\n        yield false\n      is imperfect with reason then\n        yield false','Bool'),'true'))
    for policy in ['RequireSame','PreserveEach']:
        out.append(Case('compose_same_'+policy,function(success('call compose text(first: text"left", second: text"right", policy: TextLanguagePolicy.'+policy+')')),'left\n\nright'))
        out.append(Case('compose_sections_'+policy,function(success('call compose text(first: text"left", second: text"right", policy: TextLanguagePolicy.'+policy+')','document.content is [TextBlock.Section with text"left", TextBlock.Section with text"right"]','Bool'),'Bool'),'true'))
    common='''def tagged(value of String, language of String) ret Outcome of Text because TextIssue =
  return call make text(content: [TextBlock.Paragraph with [TextInline.Literal with value]], language: language, annotations: [TextAnnotation {name: "label", value: language}], provenance: [])

'''
    prefix='let left be when call tagged(value: "Olá", language: "pt-AO")\n  is perfect with value then\n    yield value\n  is imperfect with reason then\n    return false\nlet right be when call tagged(value: "Hello", language: "en")\n  is perfect with value then\n    yield value\n  is imperfect with reason then\n    return false\n'
    out.append(Case('compose_preserve_child_metadata',common+function(prefix+success('call compose text(first: left, second: right, policy: TextLanguagePolicy.PreserveEach)','(document.language is "und") and (document.content is [TextBlock.Section with left, TextBlock.Section with right]) and (document.annotations is []) and (document.provenance is [])','Bool'),'Bool'),'true'))
    conflict='return when call compose text(first: left, second: right, policy: TextLanguagePolicy.RequireSame)\n  is perfect with document then\n    yield false\n  is imperfect with reason then\n    yield when reason\n      is TextIssue.LanguageConflict with tags then\n        yield (tags.left is "pt-ao") and (tags.right is "en")\n      otherwise\n        yield false'
    out.append(Case('compose_language_conflict',common+function(prefix+conflict,'Bool'),'true'))
    out.append(Case('captured_structured_text',function('let source be text"captured"\nlet render be function() ret String =\n  return call plain text(from: source)\nreturn call render()'),'captured'))
    out.append(Case('text_in_generic_record','type Box with any T has\n  value of T\n\n'+function('let record as Box of (Text) be Box { value: text"stored" }\nreturn call plain text(from: record.value)'),'stored'))
    for tag in ['', 'en_US',' en','en-','en--US','123','é','e','en-a','en-1901-1901','en-a-foo-a-bar']:
        out.append(Case('invalid_language_'+repr(tag),expect_issue(make(language=tag),'InvalidLanguage'),'InvalidLanguage'))
    for name,value in [('', 'x'),('a\n','x'),('x'*129,'x')]:
        out.append(Case('invalid_annotation_'+repr(name),expect_issue(make(annotations='['+ann(name,value)+']'),'InvalidAnnotation'),'InvalidAnnotation'))
    out.append(Case('invalid_nested_annotation',expect_issue(make('['+para('TextInline.Span with TextSpan { children: ['+lit('x')+'], annotations: ['+ann('','x')+'] }')+']'),'InvalidAnnotation'),'InvalidAnnotation'))
    for source,op,ref in [('', 'read',None),('file','',None),('file\n','read',None),('file','read','')]:
        out.append(Case('invalid_provenance_'+repr((source,op,ref)),expect_issue(make(provenance='['+provenance(source,op,ref)+']'),'InvalidProvenance'),'InvalidProvenance'))
    for name,body,ty in [
        ('private_constructor','return Text { content: [], language: "und", annotations: [], provenance: [] }','Text'),
        ('invalid_content_type','return call make text(content: "hello", language: "und", annotations: [], provenance: [])','Outcome of Text because TextIssue'),
        ('invalid_policy','return call compose text(first: text"a", second: text"b", policy: true)','Outcome of Text because TextIssue'),
        ('no_order','return text"a" < text"b"','Bool'),
    ]:
        out.append(Case(name,function(body,ty),diagnostic='E_TYPE'))
    rng=random.Random(20260920)
    alphabet=['a','ç','😀','中','\n','\t','${data}','<tag>']
    for i in range(generated):
        values=[''.join(rng.choice(alphabet) for _ in range(rng.randrange(0,6))) for _ in range(rng.randrange(0,7))]
        blocks='['+', '.join(para(lit(s)) for s in values)+']'
        out.append(Case('generated_paragraphs_'+str(i),function(success(make(blocks))), '\n\n'.join(values)))
    assert len(out)==len({c.name for c in out})
    return out


def package_cases():
    manifest='[project]\nname="text-review"\nlanguage="0.0.1"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n[grants]\n[modules]\n"Document"="document.rava"\n"Application"="application.rava"\n'
    source='domain Document\npublic def build(value of String) ret Text =\n  return call make plain text(from: value)\n'
    app='domain Application\nimport Document as D\ndef main() ret String =\n  return call plain text(from: call D.build(value: "Olá package"))\n'
    yield ('package_text_value',{'rava.toml':manifest,'document.rava':source,'application.rava':app},'Olá package')
    source='domain Document\npublic def capture(value of Text) ret Function() ret (String) requires [] =\n  let render be function() ret String =\n    return call plain text(from: value)\n  return render\n'
    app='domain Application\nimport Document as D\ndef main() ret String =\n  let render be call D.capture(value: text"captured module")\n  return call render()\n'
    yield ('package_text_closure',{'rava.toml':manifest,'document.rava':source,'application.rava':app},'captured module')


def main(arguments=None):
    return runner.main(arguments, source_cases=cases, packages=package_cases,
        package_json_output=False, scope='M06-01b structured Text semantic and package execution')
if __name__=='__main__':raise SystemExit(main())
