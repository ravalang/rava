"""HTML source/runtime acceptance derived from R059-R061 and the safe profile."""
from driver import Case,function,string
from html import escape

def render(body):return 'call render html(value: html"""'+body+'""")'
def external(body):
    return function('return when call parse html(from: '+string(body)+')\n  is perfect with document then\n    yield call render html(value: document)\n  is imperfect with reason then\n    yield "unexpected rejection"')
def rejects(body):
    return function('return when call parse html(from: '+string(body)+')\n  is perfect with document then\n    yield "unexpected acceptance"\n  is imperfect with reason then\n    yield "rejected"')

def cases():
    rows=[]
    good=[('empty',''),('plain','Hello, ação 😀'),('element','<p>Hello</p>'),('forest','<p>first</p><p>second</p>'),
        ('nested','<section><h1>Title</h1><ul><li>A</li><li>B</li></ul></section>'),
        ('void','<p>a<br>b</p><hr>'),('self_close','<div/>'),('case_normalization','<DIV CLASS="panel"><BR></DIV>'),
        ('entities','<p>&lt; &amp; &quot; &#65; &#x1F600;</p>'),
        ('quoted_attributes','<p id="a" title=\'quote " &amp; value\'>x</p>'),
        ('https_image','<img src="https://example.test/a.png" alt="&lt;image&gt;">'),
        ('https_query','<a href="https://example.test/?a=1&amp;b=2">go</a>')]
    for name,body in good:
        expected='<div></div>' if name=='self_close' else body
        if name=='case_normalization':expected='<div class="panel"><br></div>'
        rows.append(Case('html_literal_'+name,function('return '+render(body)),expected,mode='html'))
        rows.append(Case('html_external_'+name,external(body),expected,mode='html'))
    for name,value in [('script','</p><script>alert("x")</script><p>'),('attribute','" onmouseover="bad'),('unicode','ação 😀 e\u0301'),('dollars','${missing} $$'),('newlines','one\n\ntwo'),('entity_looking','&amp; &#60;')]:
        rows.append(Case('html_child_'+name,function('let value be '+string(value)+'\nreturn '+render('<p>${value}</p>')),'<p>'+escape(value,quote=False)+'</p>',mode='html'))
    rows.append(Case('html_text_hole',function('let value be text"<b>text</b>"\nreturn '+render('<p>${value}</p>')),'<p>&lt;b&gt;text&lt;/b&gt;</p>',mode='html'))
    rows.append(Case('html_subtree_hole',function('let value be html"""<strong>child</strong>"""\nreturn '+render('<p>${value}${value}</p>')),'<p><strong>child</strong><strong>child</strong></p>',mode='html'))
    rows.append(Case('html_attribute_hole',function('let value be '+string('" autofocus="yes & < >')+'\nreturn '+render('<p title="${value}">x</p>')),'<p title="'+escape('" autofocus="yes & < >',quote=True)+'">x</p>',mode='html'))
    rows.append(Case('html_template_dollars',function('return '+render('<p>$$ $${missing}</p>')),'<p>$ ${missing}</p>',mode='html'))
    rows.append(Case('html_external_dollars',external('<p>$$ ${missing}</p>'),'<p>$$ ${missing}</p>',mode='html'))
    rows.append(Case('html_captured_hole',function('let name be "capture"\nlet build be function() ret Html =\n  return html"""<p>${name}</p>"""\nreturn call render html(value: call build())'),'<p>capture</p>',mode='html'))
    rows.append(Case('html_constant_hole','let name be "constant"\nlet document be html"""<p>${name}</p>"""\n'+function('return call render html(value: document)'),'<p>constant</p>',mode='html'))
    rows.append(Case('html_shadowed_hole','let name be "constant"\n'+function('let name be "local"\nreturn '+render('<p>${name}</p>')),'<p>local</p>',mode='html'))
    rows.append(Case('html_nested_document_capture',function('let fragment be html"""<b>shared</b>"""\nlet build be function() ret Html =\n  return html"""<div>${fragment}</div>"""\nreturn call render html(value: call build())'),'<div><b>shared</b></div>',mode='html'))
    invalid=[('unclosed','<p>'),('misnested','<p><b>x</p></b>'),('void_closing','<br></br>'),('bare_attribute','<p title=x>x</p>'),
        ('duplicate_attribute','<p title="a" TITLE="b">x</p>'),('script','<script>x</script>'),('style_tag','<style>x</style>'),
        ('iframe','<iframe></iframe>'),('object','<object></object>'),('embed','<embed>'),('base','<base href="https://example.test/">'),('link','<link href="https://example.test/">'),
        ('style_attribute','<p style="color:red">x</p>'),('handler_attribute','<p oNcLiCk="bad">x</p>'),('srcdoc','<p srcdoc="&lt;script&gt;bad&lt;/script&gt;">x</p>')]
    for name,body in invalid:
        rows.append(Case('html_bad_literal_'+name,function('return '+render(body)),diagnostic='E_FORMAT'))
        rows.append(Case('html_bad_external_'+name,rejects(body),'rejected'))
    for name,url in [('http','http://example.test/'),('javascript','javascript:alert(1)'),('encoded_scheme','jav&#x61;script:alert(1)'),('data','data:text/html,test'),('file','file:///etc/passwd'),('network_path','//evil.test/x'),('backslash','https://good.test\\@evil.test'),('control','java&#9;script:bad')]:
        body='<a href="'+url+'">x</a>'
        rows.append(Case('html_bad_url_'+name,function('return '+render(body)),diagnostic='E_FORMAT'))
        rows.append(Case('html_external_url_'+name,rejects(body),'rejected'))
    for name,body in [('partial_attribute','<p title="prefix ${value}">x</p>'),('tag_hole','<${value}>x</${value}>'),('name_hole','<p ${value}="x">y</p>'),('expression','<p>${value + 1}</p>'),('qualified','<p>${value.field}</p>')]:
        rows.append(Case('html_hole_context_'+name,function('let value be "x"\nreturn '+render(body)),diagnostic='E_FORMAT'))
    for name,ty,body in [('number','Number','<p>${value}</p>'),('json','Json','<p>${value}</p>'),('bool','Bool','<p>${value}</p>'),('capability','FileRead','<p>${value}</p>'),('raw_url','String','<a href="${value}">x</a>')]:
        src='def invalid(value of '+ty+') ret Html =\n  return html"""'+body+'"""\n\n'+function('return "unused"')
        rows.append(Case('html_hole_type_'+name,src,diagnostic='E_TYPE'))
    for ending in ['\n','\r\n','\r']:
        src=('def bad(value of Number) ret Html =\n  # ação 😀\n  return html"""<p>${value}</p>"""\n').replace('\n',ending)
        rows.append(Case('html_original_span_'+repr(ending),src,diagnostic='E_TYPE',token='value',token_offset=src.encode().rindex(b'value')))
    rows.append(Case('html_missing_name',function('return '+render('<p>${missing}</p>')),diagnostic='E_SCOPE',token='missing'))
    rows.append(Case('html_depth_limit',function('return '+render('<div>'*129+'x'+'</div>'*129)),diagnostic='E_LIMIT'))
    return rows
