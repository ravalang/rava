"""Check the preview's three acceptance failures and two compiler-boundary defects."""
from driver import Case,main,function
from acceptance import cases

def corrections():
    failed={'markdown_literal_indented','markdown_external_indented','jsx_duplicate_property'}
    rows=[c for c in cases() if c.name in failed]
    rows.append(Case('malformed_component_trailing_dot','def main() ret Ui =\n  return jsx"""<C./>"""\n',diagnostic='E_FORMAT'))
    for depth in [128,129]:
        body='<div>'*depth+'x'+'</div>'*depth
        source=function('return call render html(value: html"""'+body+'""")')
        rows.append(Case('logical_depth_'+str(depth),source,body if depth==128 else None,diagnostic='E_LIMIT' if depth==129 else None,mode='html'))
    return rows
if __name__=='__main__':raise SystemExit(main(corrections()))
