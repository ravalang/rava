from driver import main
from html_cases import cases as html_cases
from markdown_cases import cases as markdown_cases
from jsx_cases import cases as jsx_cases
from url_cases import cases as url_cases

def cases():
    rows=html_cases()+markdown_cases()+jsx_cases()+url_cases()
    assert len(rows)==len({row.name for row in rows})
    return rows
if __name__=='__main__':raise SystemExit(main(cases()))
