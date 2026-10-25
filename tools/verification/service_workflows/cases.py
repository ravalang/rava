"""Fixed composition and result-retention cases for the published M06 service interfaces."""
from pathlib import Path
import hashlib,json
Q=Path(__file__).resolve().parent
PREFIX='let source_marker be "Luanda 🦉 e\u0301"\n\n'
MAIN='\ndef main() ret Bool =\n  return true\n'
PREPARE='''def prepare(from content of Text) ret Outcome of EmailDocument because MailIssue =
  let page be html"""<article><p>${content}</p></article>"""
  let bytes be call encode utf8(from: call plain text(from: content))
  let attachment be call mail attachment(name: "report.txt", content: bytes, type: "text/plain")?
  return call make email(subject: "Report", body: content, html: present with page, attachments: [attachment])
'''
ANALYSIS='''type FailedSummary has
  transcript of Transcript
  and issue of TextServiceIssue

type AnalysisIssue is either
  SpeechFailed with SpeechIssue
  or SummaryFailed with FailedSummary

type Analysis has
  transcript of Transcript
  and summary of Summary

def analyse(from audio of Audio, speech recognizer of SpeechProvider, language summarizer of TextProvider) ret Outcome of Analysis because AnalysisIssue requires [Network] =
  let transcript be when call transcribe audio(from: audio, using: recognizer)
    is perfect with value then
      yield value
    is imperfect with reason then
      return imperfect with AnalysisIssue.SpeechFailed with reason
  let summary be when call summarize text(from: transcript.content, using: summarizer)
    is perfect with value then
      yield value
    is imperfect with reason then
      return imperfect with AnalysisIssue.SummaryFailed with FailedSummary { transcript: transcript, issue: reason }
  return perfect with Analysis { transcript: transcript, summary: summary }
'''
SAVE='''type UnsavedAnalysis has
  analysis of Analysis
  and issue of FileWriteIssue

def persist(from analysis of Analysis, to path of RelativePath, using writer of FileWrite) ret Outcome of WriteReceipt because UnsavedAnalysis requires [FileWrite] =
  let encoded be call encode utf8(from: call plain text(from: analysis.summary.content))
  return when call save file(content: encoded, to: path, using: writer)
    is perfect with receipt then
      yield perfect with receipt
    is imperfect with reason then
      yield imperfect with UnsavedAnalysis { analysis: analysis, issue: reason }
'''
DELIVER='''type UnsentDocument has
  document of EmailDocument
  and issue of MailIssue

def deliver(from document of EmailDocument, to recipients of List of Recipient, using provider of MailProvider) ret Outcome of DeliveryReport because UnsentDocument requires [Network] =
  return when call send message(to: recipients, content: document, using: provider)
    is perfect with receipt then
      yield perfect with receipt
    is imperfect with reason then
      yield imperfect with UnsentDocument { document: document, issue: reason }
'''
CHAIN='''type WorkflowIssue is either
  Analyse with AnalysisIssue
  or Save with UnsavedAnalysis
  or Document with MailIssue
  or Send with UnsentDocument

type WorkflowResult has
  analysis of Analysis
  and saved of WriteReceipt
  and delivered of DeliveryReport

def workflow(from audio of Audio, speech speech of SpeechProvider, language language of TextProvider, to destination of RelativePath, files writer of FileWrite, recipients recipients of List of Recipient, mail mail of MailProvider) ret Outcome of WorkflowResult because WorkflowIssue requires [Network, FileWrite] =
  let analysis be when call analyse(from: audio, speech: speech, language: language)
    is perfect with value then
      yield value
    is imperfect with reason then
      return imperfect with WorkflowIssue.Analyse with reason
  let saved be when call persist(from: analysis, to: destination, using: writer)
    is perfect with value then
      yield value
    is imperfect with reason then
      return imperfect with WorkflowIssue.Save with reason
  let document be when call prepare(from: analysis.summary.content)
    is perfect with value then
      yield value
    is imperfect with reason then
      return imperfect with WorkflowIssue.Document with reason
  return when call deliver(from: document, to: recipients, using: mail)
    is perfect with receipt then
      yield perfect with WorkflowResult { analysis: analysis, saved: saved, delivered: receipt }
    is imperfect with reason then
      yield imperfect with WorkflowIssue.Send with reason
'''
PURE_PREFIX=PREPARE+'\n'
def replace_once(source,old,new):
    assert source.count(old)==1,(old,source.count(old));return source.replace(old,new,1)
def source_cases():
    rows=[]
    def add(name,text,code=None,execute=False):
        rows.append({'name':name,'source':PREFIX+text+('' if 'def main(' in text else MAIN),'diagnostic':code,'execute':execute,'stdout':'true\n' if execute else None})
    add('pure-report-preparation',PREPARE)
    add('typed-transcript-summary-chain',ANALYSIS)
    add('save-retains-completed-analysis',ANALYSIS+SAVE)
    add('send-retains-prepared-document',DELIVER)
    combined=PREPARE+ANALYSIS+SAVE+DELIVER+CHAIN
    add('complete-typed-service-workflow',combined)
    add('workflow-network-effect',replace_once(combined,'because WorkflowIssue requires [Network, FileWrite]','because WorkflowIssue requires [FileWrite]'),'E_EFFECT')
    add('workflow-filewrite-effect',replace_once(combined,'because WorkflowIssue requires [Network, FileWrite]','because WorkflowIssue requires [Network]'),'E_EFFECT')
    add('analysis-network-effect',replace_once(ANALYSIS,'because AnalysisIssue requires [Network]','because AnalysisIssue'),'E_EFFECT')
    add('save-filewrite-effect',ANALYSIS+replace_once(SAVE,'because UnsavedAnalysis requires [FileWrite]','because UnsavedAnalysis'),'E_EFFECT')
    add('mail-network-effect',replace_once(DELIVER,'because UnsentDocument requires [Network]','because UnsentDocument'),'E_EFFECT')
    add('audio-input-must-be-checked',replace_once(ANALYSIS,'from audio of Audio','from audio of Bytes'),'E_TYPE')
    add('speech-provider-kind',replace_once(ANALYSIS,'recognizer of SpeechProvider','recognizer of TextProvider'),'E_TYPE')
    add('summary-provider-kind',replace_once(ANALYSIS,'summarizer of TextProvider','summarizer of MailProvider'),'E_TYPE')
    add('mail-provider-kind',replace_once(DELIVER,'provider of MailProvider','provider of SpeechProvider'),'E_TYPE')
    add('persistence-needs-write-grant',ANALYSIS+replace_once(SAVE,'writer of FileWrite','writer of FileRead'),'E_TYPE')
    add('mail-needs-checked-recipients',replace_once(DELIVER,'recipients of List of Recipient','recipients of List of String'),'E_TYPE')
    add('summary-content-must-be-text',replace_once(ANALYSIS,'from: transcript.content','from: transcript.language'),'E_TYPE')
    add('failure-payload-keeps-nominal-type',replace_once(ANALYSIS,'transcript: transcript, issue: reason','transcript: reason, issue: reason'),'E_TYPE')
    add('mail-payload-keeps-document',replace_once(DELIVER,'document: document, issue: reason','document: provider, issue: reason'),'E_TYPE')
    add('save-cannot-drop-outcome',ANALYSIS+'''def discard(from data of Bytes, to path of RelativePath, using writer of FileWrite) ret Bool requires [FileWrite] =
  let unused be call save file(content: data, to: path, using: writer)
  return true
''','E_UNCONSUMED_RESULT')
    add('send-cannot-drop-outcome','''def discard(from document of EmailDocument, to recipients of List of Recipient, using provider of MailProvider) ret Bool requires [Network] =
  let unused be call send message(to: recipients, content: document, using: provider)
  return true
''','E_UNCONSUMED_RESULT')
    add('callback-effect-is-compositional','''def invoke(from document of EmailDocument, to recipients of List of Recipient, using provider of MailProvider) ret Outcome of DeliveryReport because MailIssue requires [Network] =
  let action be function() ret Outcome of DeliveryReport because MailIssue =
    return call send message(to: recipients, content: document, using: provider)
  return call action()
''','E_EFFECT')
    add('callback-declared-effect','''def invoke(from document of EmailDocument, to recipients of List of Recipient, using provider of MailProvider) ret Outcome of DeliveryReport because MailIssue requires [Network] =
  let action be function() ret Outcome of DeliveryReport because MailIssue requires [Network] =
    return call send message(to: recipients, content: document, using: provider)
  return call action()
''')
    add('email-private-storage','''def inspect(from document of EmailDocument) ret Text =
  return document._body
''','E_TYPE')
    add('provider-private-storage','''def inspect(from provider of MailProvider) ret ProviderGrant =
  return provider._grant
''','E_TYPE')
    add('email-constructor-is-checked','''def inspect() ret EmailDocument =
  return EmailDocument {}
''','E_TYPE')
    add('prepared-document-text-preserved',PURE_PREFIX+r'''def main() ret Bool =
  return when call prepare(from: text"Olá 🦉\nLine 2")
    is perfect with document then
      yield call plain text(from: call email text(from: document)) is "Olá 🦉\nLine 2"
    is imperfect with issue then
      yield false
''',execute=True)
    add('text-metadata-kept',PURE_PREFIX+r'''def main() ret Bool =
  let content be when call make text(content: [TextBlock.Paragraph with [TextInline.Literal with "Olá"]], language: "pt-AO", annotations: [], provenance: [])
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  return when call prepare(from: content)
    is perfect with document then
      let retained be call email text(from: document)
      yield retained.language is "pt-ao" and call plain text(from: retained) is "Olá"
    is imperfect with issue then
      yield false
''',execute=True)
    add('structured-html-escapes-text',PURE_PREFIX+r'''def main() ret Bool =
  return when call prepare(from: text"<note>& \"quoted\"")
    is perfect with document then
      yield when call email html(from: document)
        is present with page then
          yield call render html(value: page) is "<article><p>&lt;note&gt;&amp; \"quoted\"</p></article>"
        is absent then
          yield false
    is imperfect with issue then
      yield false
''',execute=True)
    add('unsent-payload-retains-document',PURE_PREFIX+r'''type Unsent has
  document of EmailDocument
  and issue of MailIssue

def fail(from document of EmailDocument) ret Outcome of DeliveryReport because Unsent =
  return imperfect with Unsent { document: document, issue: MailIssue.Unavailable }

def main() ret Bool =
  let document be when call prepare(from: text"Completed work")
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  return when call fail(from: document)
    is perfect with receipt then
      yield false
    is imperfect with retained then
      yield call plain text(from: call email text(from: retained.document)) is "Completed work"
''',execute=True)
    add('closure-tail-document-retention',PURE_PREFIX+r'''def forward(from document of EmailDocument, times count of Int) ret EmailDocument =
  return when count == 0
    is true then
      yield document
    is false then
      yield call forward(from: document, times: count - 1)

def main() ret Bool =
  let document be when call prepare(from: text"Captured report")
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  let captured be function() ret EmailDocument =
    return document
  let retained be call forward(from: call captured(), times: 200)
  return call plain text(from: call email text(from: retained)) is "Captured report" and call size(of: call email attachments(from: retained)) == 1
''',execute=True)
    add('empty-recipient-validation-is-explicit','''def main() ret Bool =
  return when call recipient(from: "")
    is perfect with value then
      yield false
    is imperfect with issue then
      yield when issue
        is MailIssue.InvalidRecipient then
          yield true
        otherwise
          yield false
''',execute=True)
    assert len(rows)==32 and len({r['name'] for r in rows})==32
    return rows
if __name__=='__main__':
    rows=source_cases();record={'scope':'Service composition and retained values; static effects/type diagnostics and pure execution only','cases':rows,'generator_sha256':hashlib.sha256(Path(__file__).read_bytes()).hexdigest()};(Q/'cases.json').write_text(json.dumps(record,indent=2,ensure_ascii=False)+'\n');print('Fixed',len(rows),'source programs;',sum(r['execute'] for r in rows),'pure executable cases')
