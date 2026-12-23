#!/bin/sh
set -eu
cd "$(dirname "$0")"

out=../target/website
mdbook build
cp -R index.html style.css site.js assets architecture components demo "$out/"

# Markdown links point to files on GitHub. Pages has a gallery and no source tree.
sed -i \
  -e 's|href="\.\./components/"|href="../index.html#components"|g' \
  -e 's|href="\.\./\.\./crates/|href="https://github.com/orhun/ratspace/blob/main/crates/|g' \
  "$out"/docs/*.html
