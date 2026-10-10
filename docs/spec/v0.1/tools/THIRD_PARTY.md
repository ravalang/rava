# Generated parser notice

`generated_parser.py` is generated from `grammar.lark` with Lark 1.3.1's standalone generator. The file keeps the upstream copyright and Mozilla Public License 2.0 notice emitted by Lark.

Upstream project: https://github.com/lark-parser/lark
License: https://mozilla.org/MPL/2.0/
Generator documentation: https://lark-parser.readthedocs.io/en/stable/tools.html

The generated parse tables are build artifacts. Rebuild them from the package grammar with the pinned generator. `rebuild_parser.py` records the grammar and parser hashes in `parser-build.json`.

Maintainers need Lark 1.3.1 to rebuild the parser. Running `check_spec.py` requires Python 3.9 or later. After a rebuild, run the specification checks and commit the updated parser together with its build record.

Project-wide licensing is tracked separately from this generated-parser notice.
