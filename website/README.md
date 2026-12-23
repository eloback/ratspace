# Ratspace website

The landing page is static HTML, CSS and JavaScript. The [documentation](docs/README.md)
uses [mdBook](https://rust-lang.github.io/mdBook/). Edit the Markdown in `docs/`
and add new pages to [SUMMARY.md](docs/SUMMARY.md). Use relative `.md` links
so the guides are also readable on GitHub.

## Local preview

From the repository root, install mdBook once and build the site.

```sh
cargo install mdbook --locked --version 0.5.4
./website/build.sh
python3 -m http.server 8000 --directory target/website
```

Open [the homepage](http://localhost:8000/) or [the docs](http://localhost:8000/docs/).
Run the build again after editing. GitHub Pages publishes the same output
when website changes reach `main`.
