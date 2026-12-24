#!/bin/sh
set -eu
cd "$(dirname "$0")"

out=../target/website
mdbook build
cp install.sh ../crates/ratspace/config/ratspace.toml "$out/"
cp -R index.html style.css site.js assets architecture components demo "$out/"

# Keep source links relative on GitHub and point Pages readers to the repository.
sed -i 's|href="\.\./\.\./crates/|href="https://github.com/orhun/ratspace/blob/main/crates/|g' "$out"/docs/*.html
