#!/bin/sh
set -eu
cd "$(dirname "$0")"

out=../target/website
mdbook build
cp -R index.html style.css site.js assets architecture components demo "$out/"

# Pages has no directory listings or source tree.
sed -i \
  -e 's|href="\.\./components/"|href="https://github.com/orhun/ratspace/tree/main/website/components/"|g' \
  -e 's|href="\.\./\.\./crates/|href="https://github.com/orhun/ratspace/blob/main/crates/|g' \
  "$out"/docs/*.html
