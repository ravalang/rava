"""Execute the five published markup guide programs against fixed document expectations."""
from __future__ import annotations
from dataclasses import replace
from pathlib import Path
import json,re,sys
HERE=Path(__file__).resolve().parent
ROOT=next(p for p in HERE.parents if (p/'tools/native_qualification.py').exists())
sys.path.insert(0,str(ROOT/'tools/verification/media/markup'))
import driver
ORIGINAL=driver.output_problem

def outcome_html(output,case):
    if case.mode!='outcome-html':return ORIGINAL(output,case)
    if not output.startswith('perfect(') or not output.endswith(')\n'):return 'expected successful Html serialization outcome'
    try:value=json.loads(output[len('perfect('):-2])
    except (ValueError,TypeError):return 'invalid successful String outcome'
    if not isinstance(value,str):return 'expected String payload'
    return ORIGINAL(value+'\n',replace(case,mode='markdown-html'))

def cases():
    path=ROOT/'docs/guides/MARKUP.md'
    sources=re.findall(r'```rava\n(.*?)```',path.read_text(),re.S)
    assert len(sources)==5
    expected=[
      ('html','<section><h1>Olá, Lina!</h1><p>Ready &amp; checked.</p></section>'),
      ('outcome-html','<a href="https://example.com/reports">Open report</a>'),
      ('outcome-html','<h1>Report</h1><p>Prepared for Lina.</p><ul><li>Collected</li><li>Reviewed</li></ul>'),
      ('html','<section><h2>Your report</h2><p>Ready for review.</p></section>'),
      ('exact','true'),
    ]
    return [driver.Case('guide_'+str(i+1),s,expected=e,mode=m) for i,(s,(m,e)) in enumerate(zip(sources,expected))]

if __name__=='__main__':
    driver.output_problem=outcome_html
    raise SystemExit(driver.main(cases()))
