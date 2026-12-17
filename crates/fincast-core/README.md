# fincast-core

The core of fincast: the models, the steps of the pipeline, file and folder
naming, tagging and the per-folder manifest. It does no input or output of its
own and builds for WebAssembly.

This crate is one of the parts of [fincast](https://crates.io/crates/fincast),
the command line tool that turns podcasts, YouTube videos and LinkedIn videos
into ordered MP3 folders for swimming headphones. It is published because
fincast is built from it, not as a library to build on: all the parts carry
fincast's version number, and what they offer can change with any release.

To use fincast, install the tool itself:

```
cargo install --locked fincast
```

Documentation: <https://adaschevici.github.io/fincast/> ·
Source: <https://github.com/adaschevici/fincast>

## License

Licensed under either of the Apache License, Version 2.0 (`LICENSE-APACHE`) or
the MIT license (`LICENSE-MIT`), at your option.
