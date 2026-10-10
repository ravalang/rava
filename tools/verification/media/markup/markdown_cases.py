"""CommonMark/profile and typed-interpolation acceptance for M06-02."""
from driver import Case,function,string
from html import escape

def html_result(expression):
    return 'return when call markdown to html(value: '+expression+')\n  is perfect with html then\n    yield call render html(value: html)\n  is imperfect with reason then\n    yield "unexpected conversion failure"'
def literal(body):return 'markdown"""'+body+'"""'
def parse_result(body):
    return 'let document be when call parse markdown(from: '+string(body)+')\n  is perfect with value then\n    yield value\n  is imperfect with reason then\n    return "unexpected parse failure"\n'+html_result('document')
def rejected_parse(body):
    return function('return when call parse markdown(from: '+string(body)+')\n  is perfect with value then\n    yield "unexpected acceptance"\n  is imperfect with reason then\n    yield "rejected"')

def cases():
    result=[]
    basics=[('empty','',''),('paragraph','Hello','<p>Hello</p>'),('heading','# Title','<h1>Title</h1>'),('setext','Title\n=====','<h1>Title</h1>'),
        ('emphasis','a *b* **c**','<p>a <em>b</em> <strong>c</strong></p>'),('list','- a\n- b','<ul><li>a</li><li>b</li></ul>'),
        ('ordered','3. a\n4. b','<ol start="3"><li>a</li><li>b</li></ol>'),('quote','> quoted','<blockquote><p>quoted</p></blockquote>'),
        ('soft_break','first\nsecond','<p>first\nsecond</p>'),('hard_break','first  \nsecond','<p>first<br>\nsecond</p>'),
        ('rule','---','<hr>'),('code_span','`<b>x</b>`','<p><code>&lt;b&gt;x&lt;/b&gt;</code></p>'),
        ('fenced','```rust\nlet x = "<tag>";\n```','<pre><code class="language-rust">let x = "&lt;tag&gt;";\n</code></pre>'),
        ('indented','    code\n    &more','<pre><code>code\n&amp;more\n</code></pre>'),
        ('https_link','[link](https://example.test/a "Title")','<p><a href="https://example.test/a" title="Title">link</a></p>'),
        ('https_image','![image](https://example.test/image.png)','<p><img src="https://example.test/image.png" alt="image"></p>'),
        ('reference','[name][ref]\n\n[ref]: https://example.test/','<p><a href="https://example.test/">name</a></p>'),
        ('autolink','<https://example.test/>','<p><a href="https://example.test/">https://example.test/</a></p>'),
        ('escaped','\\*literal\\* &amp; &#xE9;','<p>*literal* &amp; é</p>')]
    for name,body,expected in basics:
        result.append(Case('markdown_literal_'+name,function(html_result(literal(body))),expected,mode='markdown-html'))
        result.append(Case('markdown_external_'+name,function(parse_result(body)),expected,mode='markdown-html'))
    for name,value in [('syntax','*bold* [x](javascript:bad) # heading'),('markup','<script>alert("x")</script>'),('dollars','${other} $$'),('entity','&amp; &#60;'),('linebreak','first\n\nsecond')]:
        result.append(Case('markdown_inline_'+name,function('let value be '+string(value)+'\n'+html_result(literal('before ${value} after'))),'<p>before '+escape(value,quote=False)+' after</p>',mode='markdown-html'))
    result.append(Case('markdown_text_hole',function('let value be text"<b>literal</b>"\n'+html_result(literal('${value}'))),'<p>&lt;b&gt;literal&lt;/b&gt;</p>',mode='markdown-html'))
    result.append(Case('markdown_subtree_block',function('let child be markdown"""## Child\n\n*text*"""\n'+html_result(literal('Start\n\n${child}\n\nEnd'))),'<p>Start</p><h2>Child</h2><p><em>text</em></p><p>End</p>',mode='markdown-html'))
    for name,template,value,expected in [
        ('code_span','`${value}`','`*x*`','<p><code>`*x*`</code></p>'),
        ('code_fence','```\n${value}\n```','```\n<script>bad</script>','<pre><code>```\n&lt;script&gt;bad&lt;/script&gt;\n</code></pre>'),
        ('image_alt','![${value}](https://example.test/image.png)','"](<script>)','<p><img src="https://example.test/image.png" alt="&quot;](&lt;script&gt;)"></p>'),
        ('link_text','[${value}](https://example.test/)','[evil](https://evil.test)','<p><a href="https://example.test/">[evil](https://evil.test)</a></p>')]:
        result.append(Case('markdown_hole_'+name,function('let value be '+string(value)+'\n'+html_result(literal(template))),expected,mode='markdown-html'))
    for name,body in [('raw_inline','a <b>x</b>'),('raw_block','<div>unsafe</div>'),('script','<script>bad</script>')]:
        result.append(Case('markdown_bad_literal_'+name,function(html_result(literal(body))),diagnostic='E_FORMAT'))
        result.append(Case('markdown_bad_external_'+name,rejected_parse(body),'rejected'))
    for name,dest in [('relative','/app/page'),('http','http://example.test/'),('script','javascript:alert%281%29'),('data','data:text/html,unsafe'),('network','//evil.test/path'),('mail','mailto:person@example.test')]:
        expression=literal('[link]('+dest+')')
        body='return when call markdown to html(value: '+expression+')\n  is perfect with value then\n    yield "unexpected success"\n  is imperfect with reason then\n    yield when reason\n      is FormatIssue.UnsafeUrl then\n        yield "UnsafeUrl"\n      otherwise\n        yield "wrong issue"'
        result.append(Case('markdown_conversion_url_'+name,function(body),'UnsafeUrl'))
    for name,template in [('destination','[x](${value})'),('title','[x](https://example.test/ "${value}")'),('reference_destination','[x]\n\n[x]: ${value}'),('fence_info','```${value}\nx\n```')]:
        result.append(Case('markdown_invalid_hole_'+name,function('let value be "data"\n'+html_result(literal(template))),diagnostic='E_FORMAT'))
    result.append(Case('markdown_wrong_subtree_position',function('let child be markdown"""# Child"""\n'+html_result(literal('prefix ${child} suffix'))),diagnostic='E_TYPE'))
    result.append(Case('markdown_external_dollars',function(parse_result('${name} $$')),'<p>${name} $$</p>',mode='markdown-html'))
    result.append(Case('markdown_source_dollars',function(html_result(literal('$${name} $$'))),'<p>${name} $</p>',mode='markdown-html'))
    result.append(Case('markdown_captured_hole',function('let name be "capture"\nlet make be function() ret Markdown =\n  return markdown"""Hello ${name}"""\n'+html_result('call make()')),'<p>Hello capture</p>',mode='markdown-html'))
    roundtrips=[literal('*emphasis* and **strong**\n\n> block\n\n- first\n- second'),literal('```\n<tag>\n```'),literal('[label](https://example.test/a "title")'),literal('first  \nsecond'),literal('Hello ${value} world')]
    for index,expression in enumerate(roundtrips):
        body='let value be '+string('` **strong** <script>x</script> [link](javascript:bad)\n\n# h')+'\nlet first be '+expression+'\nlet encoded be call render markdown(value: first)\nlet second be call parse markdown(from: encoded)?\nlet left be call markdown to html(value: first)?\nlet right be call markdown to html(value: second)?\nreturn perfect with ((call render html(value: left)) is (call render html(value: right)))'
        result.append(Case('markdown_roundtrip_'+str(index),function(body,'Outcome of Bool because FormatIssue'),'perfect(true)'))
    for ending in ['\n','\r\n','\r']:
        src=('def bad(value of Number) ret Markdown =\n  # ação 😀\n  return markdown"""Hello ${value}"""\n').replace('\n',ending)
        result.append(Case('markdown_original_span_'+repr(ending),src,diagnostic='E_TYPE',token='value',token_offset=src.encode().rindex(b'value')))
    return result
