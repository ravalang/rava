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
npx next build
# The installer is served from the site's root (Design 134, decision 9).
cp install/install.sh out/install.sh
