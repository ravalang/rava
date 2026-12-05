#!/bin/sh
# The site build (Design 134): examples, reference, styles, pages. Run from the repository's site/ folder.
set -e
cd "$(dirname "$0")/.."
RAVA="${RAVA:-rava}"
PYTHON="${PYTHON:-python3}"
export RAVA
node --test scripts/declaration.test.mjs
"$PYTHON" -B ../tools/site_examples.py --rava "$RAVA" --output generated/examples.json
node scripts/reference.mjs
node scripts/css.mjs
# Compile the Rava grammar once before Next starts its workers: tree-sitter compiles on first use,
# and parallel first uses race on the library, failing with "No such file or directory".
TREE_SITTER_LIBDIR="$(cd .. && pwd)/target/site-tree-sitter"
export TREE_SITTER_LIBDIR
mkdir -p "$TREE_SITTER_LIBDIR"
warm="$(mktemp -d)"
printf 'domain Main\n' > "$warm/warm.rava"
printf '{"parser-directories":["%s"]}' "$(cd .. && pwd)/editors" > "$warm/config.json"
"${RAVA_TREE_SITTER:-tree-sitter}" highlight --html --css-classes \
  --query-paths "$(cd .. && pwd)/editors/zed-rava/languages/rava/highlights.scm" \
  --config-path "$warm/config.json" "$warm/warm.rava" > /dev/null
rm -rf "$warm"
npx next build
# The installer is served from the site's root (Design 134, decision 9).
cp install/install.sh out/install.sh
