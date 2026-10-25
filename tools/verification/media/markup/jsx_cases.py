"""Typed JSX components, fragments and module identity acceptance."""
from driver import Case,function,string
from html import escape

CARD='''type CardProperties has
  title of String
public def card(properties of CardProperties, children of List of Ui) ret Ui =
  let title be properties.title
  let body be call ui fragment(children: children)
  return jsx"""<section><h1>${title}</h1>${body}</section>"""

'''
def render(body):return 'call render ui(value: jsx"""'+body+'""")'
def case(name,body,expected,prefix=''):
    return Case('jsx_'+name,prefix+function('return '+render(body)),expected,mode='html')

def cases():
    rows=[case('empty','',''),case('intrinsic','<p>Hello</p>','<p>Hello</p>'),case('fragment','<><p>a</p><p>b</p></>','<p>a</p><p>b</p>'),
        case('empty_fragment','<></>',''),case('component','<Card title="Report"><p>body</p></Card>','<section><h1>Report</h1><p>body</p></section>',CARD),
        case('self_closing_component','<Card title="Empty"/>','<section><h1>Empty</h1></section>',CARD),
        case('nested_components','<Card title="Outer"><Card title="Inner"><p>end</p></Card></Card>','<section><h1>Outer</h1><section><h1>Inner</h1><p>end</p></section></section>',CARD),
        case('sibling_components','<><Card title="First"/><Card title="Second"/></>','<section><h1>First</h1></section><section><h1>Second</h1></section>',CARD)]
    for name,value in [('markup','</p><script>bad</script>'),('attributes','" onclick="bad'),('unicode','ação 😀'),('dollars','${name} $$')]:
        rows.append(Case('jsx_string_'+name,function('let value be '+string(value)+'\nreturn '+render('<p>${value}</p>')),'<p>'+escape(value,quote=False)+'</p>',mode='html'))
    rows.append(Case('jsx_text_hole',function('let value be text"<b>x</b>"\nreturn '+render('<p>${value}</p>')),'<p>&lt;b&gt;x&lt;/b&gt;</p>',mode='html'))
    rows.append(Case('jsx_ui_hole',function('let child be jsx"""<b>child</b>"""\nreturn '+render('<div>${child}</div>')),'<div><b>child</b></div>',mode='html'))
    rows.append(Case('jsx_html_explicit_conversion',function('let child be call ui from html(value: html"""<em>HTML</em>""")\nreturn '+render('<div>${child}</div>')),'<div><em>HTML</em></div>',mode='html'))
    rows.append(Case('jsx_programmatic_fragment',function('let first be call ui text(from: "<literal>")\nlet second be jsx"""<b>bold</b>"""\nreturn call render ui(value: call ui fragment(children: [first, second]))'),'&lt;literal&gt;<b>bold</b>',mode='html'))
    rows.append(Case('jsx_typed_html_output',function('let tree be jsx"""<p>tree</p>"""\nreturn call render html(value: call ui to html(value: tree))'),'<p>tree</p>',mode='html'))
    rows.append(Case('jsx_typed_property',CARD+function('let title be "<typed>"\nreturn '+render('<Card title="${title}"/>')),'<section><h1>&lt;typed&gt;</h1></section>',mode='html'))
    scalar='''type CountProperties has
  count of Int
public def count(properties of CountProperties, children of List of Ui) ret Ui =
  return when properties.count is 42 then call ui text(from: "forty-two") otherwise call ui text(from: "wrong")

'''
    rows.append(Case('jsx_int_property',scalar+function('let value be 42\nreturn '+render('<Count count="${value}"/>')),'forty-two',mode='html'))
    generic='''type BoxProperties with any T has
  value of T
public def box with any T(properties of BoxProperties of (T), children of List of Ui) ret Ui =
  return call ui fragment(children: children)

'''
    rows.append(case('generic_component','<Box value="generic"><p>child</p></Box>','<p>child</p>',generic))
    formatter='''type LabelProperties has
  value of String
  and transform of Function(value of String) ret (String) requires []
public def label(properties of LabelProperties, children of List of Ui) ret Ui =
  let transform be properties.transform
  return call ui text(from: call transform(value: properties.value))
def bracket(value of String) ret String =
  return call concatenate(left: "[", right: call concatenate(left: value, right: "]"))

'''
    rows.append(Case('jsx_function_property',formatter+function('let transform be function bracket\nreturn '+render('<Label value="typed" transform="${transform}"/>')),'[typed]',mode='html'))
    rows.append(Case('jsx_closure_only_hole',CARD+function('let title be "captured"\nlet make be function() ret Ui =\n  return jsx"""<Card title="${title}"/>"""\nreturn call render ui(value: call make())'),'<section><h1>captured</h1></section>',mode='html'))
    rows.append(Case('jsx_constant_component','let title be "constant"\n'+CARD+'let document be jsx"""<Card title="${title}"/>"""\n'+function('return call render ui(value: document)'),'<section><h1>constant</h1></section>',mode='html'))
    for name,body,code in [('missing_property','<Card/>','E_TYPE'),('unknown_property','<Card title="x" other="bad"/>','E_TYPE'),('duplicate_property','<Card title="a" title="b"/>','E_TYPE'),('reserved_children','<Card title="x" children="bad"/>','E_TYPE')]:
        rows.append(Case('jsx_'+name,CARD+function('return '+render(body)),diagnostic=code))
    rows.append(Case('jsx_wrong_property_type',CARD+function('let value be 42\nreturn '+render('<Card title="${value}"/>')),diagnostic='E_TYPE'))
    rows.append(Case('jsx_component_missing',function('return '+render('<Missing value="x"/>')),diagnostic='E_SCOPE'))
    rows.append(Case('jsx_private_component',CARD.replace('public def card','def card')+function('return '+render('<Card title="x"/>')),diagnostic='E_PRIVATE'))
    rows.append(Case('jsx_wrong_component_result',CARD.replace('ret Ui =\n  let title', 'ret String =\n  let title').replace('return jsx"""<section><h1>${title}</h1>${body}</section>"""','return "bad"')+function('return '+render('<Card title="x"/>')),diagnostic='E_TYPE'))
    rows.append(Case('jsx_effectful_component',CARD.replace('ret Ui =','ret Ui requires [State] =')+function('return '+render('<Card title="x"/>')),diagnostic='E_EFFECT'))
    for name,ty in [('html','Html'),('json','Json'),('int','Int'),('list','List of Ui')]:
        rows.append(Case('jsx_wrong_child_'+name,'def bad(value of '+ty+') ret Ui =\n  return jsx"""<p>${value}</p>"""\n'+function('return "unused"'),diagnostic='E_TYPE'))
    for name,body in [('raw_event','<button onclick="bad">x</button>'),('style','<p style="color:red">x</p>'),('script','<script>x</script>'),('attribute_fragment','<p title="x${value}">x</p>')]:
        rows.append(Case('jsx_bad_markup_'+name,function('let value be "x"\nreturn '+render(body)),diagnostic='E_FORMAT'))
    for ending in ['\n','\r\n','\r']:
        source=('def bad(value of Number) ret Ui =\n  # ação 😀\n  return jsx"""<p>${value}</p>"""\n').replace('\n',ending)
        rows.append(Case('jsx_original_span_'+repr(ending),source,diagnostic='E_TYPE',token='value',token_offset=source.encode().rindex(b'value')))
    manifest='[project]\nname="markup-review"\nlanguage="0.0.1"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n[grants]\n[modules]\nCards="cards.rava"\nApplication="application.rava"\n'
    module='domain Cards\n'+CARD
    app='domain Application\nimport Cards as C\n'+function('return '+render('<C.Card title="Module"><p>body</p></C.Card>'))
    rows.append(Case('jsx_package_component',app,'<section><h1>Module</h1><p>body</p></section>',mode='html',files={'rava.toml':manifest,'cards.rava':module,'application.rava':app}))
    private=module.replace('public def card','def card')
    rows.append(Case('jsx_package_private',app,diagnostic='E_PRIVATE',files={'rava.toml':manifest,'cards.rava':private,'application.rava':app}))
    helper=module+'''public def capture(value of String) ret Function() ret (Ui) requires [] =
  let make be function() ret Ui =
    return jsx"""<Card title="${value}"/>"""
  return make
'''
    app='domain Application\nimport Cards as C\n'+function('let make be call C.capture(value: "from module")\nreturn call render ui(value: call make())')
    rows.append(Case('jsx_package_capture',app,'<section><h1>from module</h1></section>',mode='html',files={'rava.toml':manifest,'cards.rava':helper,'application.rava':app}))
    return rows
