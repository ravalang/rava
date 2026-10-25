"""Twelve complete programs derived from M06 document/task/persistence contracts."""
from pathlib import Path
import hashlib,json
HERE=Path(__file__).resolve().parent
ROOT=next(p for p in HERE.parents if (p/'Cargo.toml').is_file())
EFFECTS='FileRead, FileWrite, Network, Clock, Random, Console, State, Task'
TITLE='Lina & Ada'
CANONICAL='{"a":"Lina & Ada","z":[1,2]}'
VIEW='<main><section><h2>Lina &amp; Ada</h2><p>Lina &amp; Ada</p></section></main>'
def lit(text):return json.dumps(text,ensure_ascii=False)
COMMON=r'''domain Integrated

type CardProperties has
  title of String

public def card(properties of CardProperties, children of List of Ui) ret Ui =
  let title be properties.title
  let contents be call ui fragment(children: children)
  return jsx"""<section><h2>${title}</h2>${contents}</section>"""

type Bundle has
  data of Json
  and prose of Text
  and markup of Html
  and notes of Markdown
  and view of Ui

def make bundle(title of String) ret Outcome of Bundle because String =
  let prose be when call make text(
    content: [TextBlock.Paragraph with [TextInline.Literal with title], TextBlock.Paragraph with [TextInline.Literal with "Relatório"]],
    language: "pt-AO", annotations: [TextAnnotation { name: "purpose", value: "review" }],
    provenance: [TextProvenance { source: "meeting", operation: "compose", reference: present with "report-42" }]
  )
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with "text"
  let data be json"""{"z":[1,2],"a":${title}}"""
  let markup be html"""<p>${title}</p>"""
  let notes be markdown"""# ${title}"""
  let child be call ui from html(value: markup)
  let view be jsx"""<main><Card title="${title}">${child}</Card></main>"""
  return perfect with Bundle { data:data, prose:prose, markup:markup, notes:notes, view:view }

def verify bundle(value of Bundle) ret Bool =
  let notes be when call markdown to html(value:value.notes)
    is perfect with html then
      yield html
    is imperfect with issue then
      return false
  return call render canonical json(value:value.data) is "{\"a\":\"Lina & Ada\",\"z\":[1,2]}" and call plain text(from:value.prose) is "Lina & Ada\n\nRelatório" and value.prose.language is "pt-ao" and value.prose.annotations is [TextAnnotation { name:"purpose", value:"review" }] and value.prose.provenance is [TextProvenance { source:"meeting", operation:"compose", reference:present with "report-42" }] and call render html(value:value.markup) is "<p>Lina &amp; Ada</p>" and call render html(value:notes) is "<h1>Lina &amp; Ada</h1>" and call render ui(value:value.view) is "<main><section><h2>Lina &amp; Ada</h2><p>Lina &amp; Ada</p></section></main>"

def verify bundles(values of List of (Outcome of Bundle because String)) ret Bool =
  return when values
    is empty then
      yield true
    has first as head and rest as tail then
      yield when head
        is perfect with value then
          yield call verify bundle(value:value) and call verify bundles(values:tail)
        is imperfect with issue then
          yield false
'''
HEADER='\ndef main(using workers of TaskAuthority, input reader of FileRead, output writer of FileWrite) ret Bool requires ['+EFFECTS+'] =\n'
PACKET='''let packet be when call make bundle(title:"Lina & Ada")
  is perfect with value then
    yield value
  is imperfect with issue then
    return false
'''
def source(body,extra=''):return COMMON+'\n'+extra+HEADER+''.join('  '+line+'\n'for line in body.strip().splitlines())
def first(expression,good,bad='false'):
    return '''return when EXPRESSION
  is perfect with values then
    yield when values
      is empty then
        yield false
      has first as head and rest as tail then
        yield when head
          is perfect with value then
            yield GOOD
          is imperfect with issue then
            yield BAD
  is imperfect with issue then
    yield false'''.replace('EXPRESSION',expression).replace('GOOD',good).replace('BAD',bad)
def make_cases():
    rows=[]
    def add(name,body,extra='',inputs=None,outputs=None,existing=None,maximum=4):
        rows.append({'name':name,'source':source(body,extra),'expected_stdout':'true\n','inputs':inputs or {},'outputs':outputs or {},'existing_outputs':existing or {},'maximum':maximum})
    for n in [1,4]:
        body=PACKET+'let job be function() ret Outcome of Bundle because String =\n  return perfect with packet\n'
        body+='return when call run tasks(in:['+','.join(['job']*n)+'], maximum:'+str(n)+', using:workers)\n  is perfect with values then\n    yield call size(of:values) is '+str(n)+' and call verify bundles(values:values)\n  is imperfect with issue then\n    yield false'
        add('documents_capture_'+str(n),body)
    add('documents_created_in_worker','let job be function() ret Outcome of Bundle because String =\n  return call make bundle(title:"Lina & Ada")\n'+first('call run tasks(in:[job], maximum:1, using:workers)','call verify bundle(value:value)'))
    add('returned_document_closure',PACKET+'let job be function() ret Outcome of (Function () ret (Bundle) requires []) because String =\n  let read be function() ret Bundle =\n    return packet\n  return perfect with read\n'+first('call run tasks(in:[job], maximum:1, using:workers)','call verify bundle(value:call value())'))
    add('nested_documents_one_permit',PACKET+'let outer be function() ret Outcome of Bundle because String requires ['+EFFECTS+'] =\n  let inner be function() ret Outcome of Bundle because String =\n    return perfect with packet\n  return when call run tasks(in:[inner], maximum:1, using:workers)\n    is perfect with values then\n      yield when values\n        is empty then\n          yield imperfect with "empty"\n        has first as head and rest as tail then\n          yield head\n    is imperfect with issue then\n      yield imperfect with "nested"\n'+first('call run tasks(in:[outer], maximum:1, using:workers)','call verify bundle(value:value)'),maximum=1)
    add('partial_document_survives',PACKET+'let job be function() ret Outcome of Int because Bundle =\n  return imperfect with packet\n'+first('call run tasks(in:[job], maximum:1, using:workers)','false','call verify bundle(value:issue)'))
    target='let destination be when call path(value:"report.html")\n  is perfect with value then\n    yield value\n  is imperfect with issue then\n    return false\n'
    digest=hashlib.sha256(VIEW.encode()).hexdigest()
    add('durable_document_from_worker',PACKET+target+'let job be function() ret Outcome of WriteReceipt because FileWriteIssue requires [FileWrite] =\n  let content be call encode utf8(from:call render ui(value:packet.view))\n  return call save file(content:content, to:destination, using:writer)\n'+first('call run tasks(in:[job], maximum:1, using:workers)','value.atomic and value.persistence is Persistence.Durable and value.content_hash is '+lit(digest)),outputs={'report.html':VIEW.encode().hex()})
    pending='type Pending has\n  bundle of Bundle\n  and issue of FileWriteIssue\n'
    add('save_collision_preserves_document',PACKET+target+'let job be function() ret Outcome of WriteReceipt because Pending requires [FileWrite] =\n  let bytes be call encode utf8(from:call render ui(value:packet.view))\n  return when call save file(content:bytes, to:destination, using:writer)\n    is perfect with receipt then\n      yield perfect with receipt\n    is imperfect with issue then\n      yield imperfect with Pending { bundle:packet, issue:issue }\n'+first('call run tasks(in:[job], maximum:1, using:workers)','false','issue.issue is FileWriteIssue.AlreadyExists and call verify bundle(value:issue.bundle)'),extra=pending,existing={'report.html':b'original report\n'.hex()},outputs={'report.html':b'original report\n'.hex()})
    add('stopped_batch_keeps_late_effect_unstarted',PACKET+target+'let ready be function() ret Outcome of Bundle because String =\n  return perfect with packet\nlet stop be function() ret Outcome of Bundle because String =\n  return imperfect with "review"\nlet late be function() ret Outcome of Bundle because String requires [FileWrite] =\n  return when call save file(content:call encode utf8(from:"unexpected"), to:destination, using:writer)\n    is perfect with receipt then\n      yield perfect with packet\n    is imperfect with issue then\n      yield imperfect with "write"\nlet report be call run until imperfect(in:[ready,stop,late], maximum:1, using:workers)\nreturn when report.state\n  is TaskStop.Imperfect with stop_index then\n    yield stop_index is call index(value:1) and report.progress.total is 3 and call size(of:report.progress.settled) is 2 and report.progress.unstarted is [call index(value:2)] and call size(of:report.progress.interrupted) is 0\n  otherwise\n    yield false',maximum=1)
    json_in=b'{"z":1.000,"a":[9007199254740993,2]}'
    json_out=b'{"a":[9007199254740993,2],"z":1}'
    body='''let input_path be when call path(value:"input.json")
  is perfect with value then
    yield value
  is imperfect with issue then
    return false
let output_path be when call path(value:"canonical.json")
  is perfect with value then
    yield value
  is imperfect with issue then
    return false
let job be function() ret Outcome of String because String requires [FileRead,FileWrite] =
  let bytes be when call read file(from:input_path, using:reader)
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with "read"
  let text be when call decode utf8(from:bytes)
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with "utf8"
  let parsed be when call parse json(from:text)
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with "json"
  let content be call render canonical json(value:parsed)
  return when call save file(content:call encode utf8(from:content), to:output_path, using:writer)
    is perfect with receipt then
      yield perfect with content
    is imperfect with issue then
      yield imperfect with "save"
'''
    add('exact_json_file_in_worker',body+first('call run tasks(in:[job], maximum:1, using:workers)','value is '+lit(json_out.decode())),inputs={'input.json':json_in.hex()},outputs={'canonical.json':json_out.hex()})
    audio=(ROOT/'crates/rava-media/tests/fixtures/tone.wav').read_bytes();identity=hashlib.sha256(audio).hexdigest()
    setup='''let path be when call path(value:"recording.wav")
  is perfect with value then
    yield value
  is imperfect with issue then
    return false
let bytes be when call read file(from:path, using:reader)
  is perfect with value then
    yield value
  is imperfect with issue then
    return false
'''
    validate='let info be call audio info(from:value)\nreturn info.frames is 4096 and info.rate is 16000 and info.channels is 1 and info.duration is 256000000 nanoseconds and info.encoded_identity is '+lit(identity)+'\n'
    extra='def verify audio(value of Audio) ret Bool =\n'+''.join('  '+l+'\n'for l in validate.splitlines())
    for created in [False,True]:
        body=setup
        if not created:body+='let sound be when call decode audio(from:bytes)\n  is perfect with value then\n    yield value\n  is imperfect with issue then\n    return false\n'
        body+='let job be function() ret Outcome of Audio because AudioIssue =\n  return '+('call decode audio(from:bytes)'if created else'perfect with sound')+'\n'
        body+=first('call run tasks(in:[job], maximum:1, using:workers)','call verify audio(value:value) and call audio bytes(from:value) is bytes')
        add('audio_'+('created_in_worker'if created else'captured_and_returned'),body,extra=extra,inputs={'recording.wav':audio.hex()})
    return rows
if __name__=='__main__':
    rows=make_cases();assert len(rows)==12
    (HERE/'cases.json').write_text(json.dumps(rows,indent=2,ensure_ascii=False)+'\n')
    print('Prepared',len(rows),'complete-program cases')
