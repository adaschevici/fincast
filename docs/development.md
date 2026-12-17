# Development

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                      # never touches the network
cargo check -p fincast-core --target wasm32-unknown-unknown
cargo deny check
```

The audio and end-to-end tests need `ffmpeg` on PATH and skip without it. To
exercise the real yt-dlp + ffmpeg pipeline offline:

```
bash scripts/serve-fixture-feed.sh 8765 &
cargo run -p fincast -- convert http://127.0.0.1:8765/feed.xml -o /tmp/out
```

Container mode is tested offline against a stand-in engine (`tests/cli.rs`,
`tests/container_script.rs`); CI also builds the real image and converts the
fixture feed through it.

Layout: `crates/fincast-core` (pure, builds for WebAssembly: models, pipeline
traits, naming, tagging, manifest), `fincast-sources` (native resolvers; today
the Apple feed lookup), `fincast-audio` (ffmpeg transcoding, tagged MP3
writing), `fincast-capture` (recording), `fincast-ytdlp` (yt-dlp backend),
`fincast-cli` (the `fincast` binary; its package is named `fincast`, which is
what `cargo install fincast` and `cargo run -p fincast` ask for).

Each crate folder has a `README.md`, which is the crate's page on crates.io,
and links to the two licence files at the top of the repository. How a
version gets to GitHub and crates.io is in [Releasing](releasing.md).

## The documentation site

The pages in `docs/` are also built into a website with
[mdBook](https://rust-lang.github.io/mdBook/). `docs/SUMMARY.md` is the table
of contents; a page that is not listed there is not part of the site.

```
mdbook serve site --open     # preview at http://localhost:3000, rebuilt as you edit
mdbook build site            # write the site to site/book
```

The look (colours, logo, the first page's layout) is in `site/theme/`, the
logo files are in `docs/assets/`. `.github/workflows/docs.yml` builds the site
for every pull request and publishes it with GitHub Pages from `main`.
