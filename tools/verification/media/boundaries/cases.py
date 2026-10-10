"""Independent cross-format composition and serializer roundtrip probes."""
from pathlib import Path
import json
from source_runner import function,rava_string

def cases():
    rows=[]
    def good(name,body,result='Bool',expected='true\n',prefix=''):
        rows.append({'name':name,'source':prefix+function(body,result),'expected':expected})
    def outcome(name,body,prefix=''):
        good(name,body,'Outcome of Bool because FormatIssue','perfect(true)\n',prefix)
    values=['*em* **strong** _italic_', '[link](javascript:alert(1))', '# title\n\n- item', '`code` `` longer ```', '<script>alert(1)</script>', '&amp; &#36;{missing}', '${missing} $$', 'Olá 😀 e\u0301', ' first\nsecond\tlast ', '![x](https://evil.example/)']
    for i,value in enumerate(values):
        body='let content be '+rava_string(value)+'\nlet document be markdown"""Before ${content} after\n"""\nlet first be call markdown to html(value: document)?\nlet encoded be call render markdown(value: document)\nlet decoded be call parse markdown(from: encoded)?\nlet second be call markdown to html(value: decoded)?\nreturn perfect with ((call render html(value: first)) is (call render html(value: second)))'
        outcome('markdown_insertion_roundtrip_'+str(i),body)
    for kind,renderer in [('html','render html'),('jsx','render ui')]:
        for i,value in enumerate(['<&\"\'>','${missing} $$','&amp; &#x3c;','Olá 😀','line1\nline2']):
            # Exact ordinary text serialization in a paragraph; quotes in text may be escaped deterministically.
            body='let content be '+rava_string(value)+'\nlet document be '+kind+'"""<p>${content}</p>"""\nlet encoded be call '+renderer+'(value: document)\nlet decoded be call parse html(from: encoded)?\nreturn perfect with (encoded is call render html(value: decoded))'
            outcome(kind+'_content_roundtrip_'+str(i),body)
    for i,source in enumerate(['> quote\n>\n> - one\n> - two\n','1. one\n\n   second paragraph\n\n2. two\n','~~~ rust\n`x` **raw** <script>\n~~~\n','***\n\n## Title *em*\n\n[link](https://example.com/a?x=1&y=2 "Title")\n','![*alternative*](https://example.com/image.png "picture")\n']):
        body='let document be call parse markdown(from: '+rava_string(source)+')?\nlet first be call markdown to html(value: document)?\nlet encoded be call render markdown(value: document)\nlet decoded be call parse markdown(from: encoded)?\nlet second be call markdown to html(value: decoded)?\nreturn perfect with ((call render html(value: first)) is call render html(value: second))'
        outcome('markdown_structures_roundtrip_'+str(i),body)
    outcome('markdown_whole_block_splice','let part be markdown"""# Part\n\nBody.\n"""\nlet document be markdown"""Before\n\n${part}\n\nAfter\n"""\nlet first be call markdown to html(value: document)?\nlet encoded be call render markdown(value: document)\nlet decoded be call parse markdown(from: encoded)?\nlet second be call markdown to html(value: decoded)?\nreturn perfect with ((call render html(value: first)) is call render html(value: second))')
    outcome('typed_url_quote_roundtrip','let target be call safe url(from: "https://example.com/a?x=1&y=2")?\nlet document be html"""<a href="${target}">Open</a>"""\nlet encoded be call render html(value: document)\nlet second be call parse html(from: encoded)?\nreturn perfect with (encoded is call render html(value: second))')
    good('typed_Html_Ui_roundtrip','let document be html"""<p>ready &amp; complete</p>"""\nlet ui be call ui from html(value: document)\nreturn (call render ui(value: ui)) is call render html(value: call ui to html(value: ui))')
    for kind,ty,renderer in [('html','Html','render html'),('markdown','Markdown','render markdown'),('jsx','Ui','render ui')]:
        literal='<p>${label}</p>' if kind!='markdown' else '*${label}*'
        prefix='let label be "constant"\ndef make() ret '+ty+' =\n  return '+kind+'"""'+literal+'"""\n\n'
        body='let document be call make()\nlet again be call make()\nreturn (call '+renderer+'(value: document)) is call '+renderer+'(value: again)'
        good(kind+'_constant_only_in_hole',body,prefix=prefix)
        body='let label be "captured"\nlet make be function() ret '+ty+' =\n  return '+kind+'"""'+literal+'"""\nlet first be call make()\nreturn first is call make()'
        good(kind+'_closure_only_in_hole',body)
    component='''type CardProperties has
  title of String

public def card(properties of CardProperties, children of List of Ui) ret Ui =
  let title be properties.title
  let body be call ui fragment(children: children)
  return jsx"""<section><h2>${title}</h2>${body}</section>"""

'''
    good('component_children_and_property','let heading be "Report"\nlet view be jsx"""<Card title="${heading}"><p>one</p><p>two</p></Card>"""\nreturn (call render ui(value: view)) is "<section><h2>Report</h2><p>one</p><p>two</p></section>"',prefix=component)
    good('component_nested_and_fragment','let view be jsx"""<><Card title="outer"><Card title="inner" /></Card><p>end</p></>"""\nreturn (call render ui(value: view)) is "<section><h2>outer</h2><section><h2>inner</h2></section></section><p>end</p>"',prefix=component)
    generic='''type Properties with any T has
  value of T

public def keep with any T(properties of Properties of (T), children of List of Ui) ret Ui =
  return call ui fragment(children: children)

'''
    good('generic_property_inference','let number be 42\nlet view be jsx"""<Keep value="${number}"><p>int</p></Keep>"""\nreturn (call render ui(value: view)) is "<p>int</p>"',prefix=generic)
    assert len(rows)==len({r['name'] for r in rows})
    return rows
if __name__=='__main__':
    p=Path(__file__).with_name('cases.json');p.write_text(json.dumps(cases(),indent=2,ensure_ascii=False)+'\n');print('Prepared',len(cases()),'independent boundary/roundtrip source programs')
