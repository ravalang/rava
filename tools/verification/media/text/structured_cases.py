"""Independent paragraph projection model and bounded generated Text programs."""
from __future__ import annotations
import json,random
from pathlib import Path
from text_compatibility import function,rava_string
SEED=20260920

def paragraphs(document):
    leaves=[]
    def inline(item):
        if item[0]=='literal':return item[1]
        if item[0]=='break':return '\n'
        return ''.join(inline(child) for child in item[1])
    for kind,content in document['blocks']:
        if kind=='section':leaves.extend(paragraphs(content))
        else:leaves.append(''.join(inline(item) for item in content))
    return leaves

def plain(document):return '\n\n'.join(paragraphs(document))

def emit(document,lines):
    def inline(item):
        if item[0]=='literal':return 'TextInline.Literal with '+rava_string(item[1])
        if item[0]=='break':return 'TextInline.LineBreak'
        children=', '.join(inline(x) for x in item[1])
        return 'TextInline.Span with TextSpan { children: ['+children+'], annotations: [TextAnnotation { name: "style", value: "emphasis" }] }'
    blocks=[]
    for kind,content in document['blocks']:
        if kind=='section':blocks.append('TextBlock.Section with '+emit(content,lines))
        else:blocks.append('TextBlock.Paragraph with ['+', '.join(inline(x) for x in content)+']')
    name='doc'+str(len(lines))
    annotations='[TextAnnotation { name: "review", value: "first" }, TextAnnotation { name: "review", value: "second" }]'
    provenance='[TextProvenance { source: "fixture", operation: "construct", reference: absent }]'
    lines.append('let '+name+' be call make text(content: ['+', '.join(blocks)+'], language: '+rava_string(document['language'])+', annotations: '+annotations+', provenance: '+provenance+')?')
    return name

def cases():
    rng=random.Random(SEED);rows=[]
    def document(depth):
        blocks=[]
        for _ in range(rng.randrange(0,5)):
            if depth and rng.randrange(4)==0:blocks.append(('section',document(depth-1)))
            else:
                inlines=[]
                for _ in range(rng.randrange(0,5)):
                    pick=rng.randrange(3)
                    if pick==0:inlines.append(('break',))
                    elif pick==1:inlines.append(('span',[('literal',rng.choice(['x','ação','😀','','e\u0301'])),('break',),('literal','z')]))
                    else:inlines.append(('literal',rng.choice(['text','', '\n', ' a ', '${content}', '<tag>', '漢字'])))
                blocks.append(('paragraph',inlines))
        return {'language':rng.choice(['und','PT-ao','EN','pt']),'blocks':blocks}
    samples=[{'language':'und','blocks':[]},{'language':'und','blocks':[('paragraph',[])]},{'language':'pt','blocks':[('paragraph',[]),('section',{'language':'en','blocks':[]}),('paragraph',[])]}]
    samples += [document(3) for _ in range(20)]
    for i,sample in enumerate(samples):
        lines=[];root=emit(sample,lines)
        lines.append('return perfect with ((call plain text(from: '+root+')) is '+rava_string(plain(sample))+' and '+root+'.language is '+rava_string(sample['language'].lower())+')')
        rows.append({'name':'generated_tree_'+str(i),'source':function('\n'.join(lines),'Outcome of Bool because TextIssue'),'expected':'perfect(true)\n','model':sample})
    # Same plaintext is intentionally distinct from equal structured values.
    body='let first be text"ab"\nlet second be call make text(content: [TextBlock.Paragraph with [TextInline.Literal with "a", TextInline.Literal with "b"]], language: "und", annotations: [], provenance: [])?\nreturn perfect with ((call plain text(from: first)) is (call plain text(from: second)) and first is not second)'
    rows.append({'name':'equal_plain_different_shape','source':function(body,'Outcome of Bool because TextIssue'),'expected':'perfect(true)\n'})
    for policy in ['RequireSame','PreserveEach']:
        body='let first be call make text(content: [TextBlock.Paragraph with [TextInline.Literal with "left"]], language: "PT", annotations: [TextAnnotation { name: "source", value: "left" }], provenance: [])?\nlet second be call make text(content: [TextBlock.Paragraph with [TextInline.Literal with "right"]], language: "pt", annotations: [TextAnnotation { name: "source", value: "right" }], provenance: [])?\nlet combined be call compose text(first: first, second: second, policy: TextLanguagePolicy.'+policy+')?\nreturn perfect with (combined.language is "pt" and combined.annotations is [] and combined.provenance is [] and (call plain text(from: combined)) is "left\\n\\nright" and combined.content is [TextBlock.Section with first, TextBlock.Section with second])'
        rows.append({'name':'composed_sections_'+policy,'source':function(body,'Outcome of Bool because TextIssue'),'expected':'perfect(true)\n'})
    assert len(rows)==26
    return rows
if __name__=='__main__':
    target=Path(__file__).with_name('structured-cases.json');target.write_text(json.dumps(cases(),indent=2,ensure_ascii=False)+'\n');print('Prepared',len(cases()),'structured Text cases, seed',SEED)
