"""Absolute and host-authorized application URL cases."""
from driver import Case,function,string

def cases():
    rows=[]
    for name,url,want in [('canonical','HTTPS://EXAMPLE.TEST','https://example.test/'),('query','https://example.test/path?a=1&b=2#c','https://example.test/path?a=1&b=2#c')]:
        body='return when call safe url(from: '+string(url)+')\n  is perfect with value then\n    yield call url text(value: value)\n  is imperfect with reason then\n    yield "rejected"'
        rows.append(Case('url_'+name,function(body),want))
    for name,url in [('relative','/reports/a'),('scheme_relative','//evil.test'),('userinfo','https://u:p@example.test'),('backslash','https://good.test\\bad'),('malformed_percent','https://example.test/%xx'),('leading_space',' https://example.test/'),('trailing_space','https://example.test/ '),('control','https://example.test/\n'),('http','http://example.test'),('data','data:text/html,x')]:
        body='return when call safe url(from: '+string(url)+')\n  is perfect with value then\n    yield "accepted"\n  is imperfect with reason then\n    yield when reason\n      is FormatIssue.UnsafeUrl then\n        yield "UnsafeUrl"\n      otherwise\n        yield "wrong issue"'
        rows.append(Case('url_reject_'+name,function(body),'UnsafeUrl'))
    setup='let url be when call safe url(from: "https://example.test/path?a=1&b=2")\n  is perfect with value then\n    yield value\n  is imperfect with reason then\n    return "unexpected failure"\n'
    rows.append(Case('url_typed_html_hole',function(setup+'return call render html(value: html"""<a href="${url}">open</a>""")'),'<a href="https://example.test/path?a=1&amp;b=2">open</a>',mode='html'))
    rows.append(Case('url_typed_jsx_hole',function(setup+'return call render ui(value: jsx"""<a href="${url}">open</a>""")'),'<a href="https://example.test/path?a=1&amp;b=2">open</a>',mode='html'))
    manifest='[project]\nname="application-url-review"\nlanguage="0.0.1"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n[grants.routes]\nkind="application_urls"\nroot="/reports/"\nmaximum_bytes=256\n[modules]\nApplication="application.rava"\n'
    def app(name,body,expected,mode='exact'):
        source='domain Application\n'+function(body).replace('def main()','def main(using routes of ApplicationUrls)')
        return Case('application_url_'+name,source,expected,mode=mode,files={'rava.toml':manifest,'application.rava':source},launch_args=('--grant','using=routes'))
    for name,path in [('valid','/reports/item?x=1#detail'),('https','https://example.test/page')]:
        body='return when call safe application url(from: '+string(path)+', using: routes)\n  is perfect with value then\n    yield call url text(value: value)\n  is imperfect with reason then\n    yield "rejected"'
        rows.append(app(name,body,path))
    for name,path in [('sibling','/reports-elsewhere/item'),('outside','/admin'),('parent','/reports/../admin'),('encoded_parent','/reports/%2e%2e/admin'),('encoded_separator','/reports/a%2fb'),('network','//evil.test/reports/'),('backslash','/reports/\\evil'),('encoded_control','/reports/%00'),('bad_escape','/reports/%zz')]:
        body='return when call safe application url(from: '+string(path)+', using: routes)\n  is perfect with value then\n    yield "accepted"\n  is imperfect with reason then\n    yield "rejected"'
        rows.append(app(name,body,'rejected'))
    body='return when call parse application html(from: '+string('<a href="/reports/42">report</a>')+', using: routes)\n  is perfect with value then\n    yield call render html(value: value)\n  is imperfect with reason then\n    yield "rejected"'
    rows.append(app('parse_html',body,'<a href="/reports/42">report</a>',mode='html'))
    body='let document be markdown"""[report](/reports/42)"""\nreturn when call markdown to application html(value: document, using: routes)\n  is perfect with value then\n    yield call render html(value: value)\n  is imperfect with reason then\n    yield "rejected"'
    rows.append(app('markdown_conversion',body,'<p><a href="/reports/42">report</a></p>',mode='html'))
    return rows
