"""Compare primary CommonMark HTML output without requiring balanced raw HTML."""
from html.parser import HTMLParser
import json,sys
VOID={'area','base','br','col','embed','hr','img','input','link','meta','param','source','track','wbr'}
class Tokens(HTMLParser):
    def __init__(self):super().__init__(convert_charrefs=True);self.tokens=[]
    def handle_starttag(self,tag,attrs):self.tokens.append(('start',tag,tuple(sorted(attrs))))
    def handle_startendtag(self,tag,attrs):
        self.handle_starttag(tag,attrs)
        if tag not in VOID:self.handle_endtag(tag)
    def handle_endtag(self,tag):self.tokens.append(('end',tag))
    def handle_data(self,data):
        if self.tokens and self.tokens[-1][0]=='text':self.tokens[-1]=('text',self.tokens[-1][1]+data)
        elif data:self.tokens.append(('text',data))
    def handle_comment(self,data):self.tokens.append(('comment',data))
    def handle_decl(self,decl):self.tokens.append(('declaration',decl))
    def handle_pi(self,data):self.tokens.append(('instruction',data))
    def unknown_decl(self,data):self.tokens.append(('unknown-declaration',data))
def tokens(source):
    parser=Tokens();parser.feed(source);parser.close();return parser.tokens

def compare(rows):
    return [{'example':row['example'],'matched':tokens(row['actual'])==tokens(row['expected']),'expected':row['expected'],'actual':row['actual']} for row in rows]
if __name__=='__main__':
    rows=json.load(sys.stdin);result=compare(rows);json.dump(result,sys.stdout,ensure_ascii=False);sys.stdout.write('\n');raise SystemExit(int(any(not row['matched'] for row in result)))
