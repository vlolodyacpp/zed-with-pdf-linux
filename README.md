# Zed with PDF for Linux

This unofficial [Zed](https://github.com/zed-industries/zed) fork adds a read-only PDF tab for local Linux projects. It uses the system Poppler tools. The upstream download links below install standard Zed without these changes.

**Experimental source build.** The development build and all 16 image viewer tests passed on Fedora 44 x86_64. A GPUI test simulates selecting Cyrillic text with the mouse, copying with Ctrl + C and navigating search results across pages. Manual UI verification is still pending.

## Build and run

Install Rust via rustup and follow the [Zed Linux build guide](docs/src/development/linux.md) for system dependencies. Install `poppler-utils` on Fedora, Debian or Ubuntu, or `poppler` on Arch. The viewer uses `pdfinfo`, `pdftocairo` and `pdftotext` (with TSV support) in `/usr/bin`.

```sh
git clone --depth 1 https://github.com/vlolodyacpp/zed-with-pdf-linux.git
cd zed-with-pdf-linux
cargo run --locked -p zed -- /absolute/path/to/document.pdf
```

Open a local PDF from the project panel or file finder. Scroll continuously through the document from the moment it opens. Split the pane to keep a PDF beside your code.

| Control | Action |
| --- | --- |
| Mouse wheel or vertical scrollbar | Scroll across page boundaries |
| Ctrl + wheel or the + and − buttons | Zoom around the center of the pane from 25% to 600% |
| Shift + wheel or horizontal scrollbar | Pan when the document is wider than the pane |
| Click the percentage | Reset to the initial fit scale |
| Arrow buttons or Page Up / Page Down | Jump to the previous or next page |
| Home / End | Jump to the first or last page |
| Ctrl + F or Find | Search using Zed’s search bar, including case, whole words and regular expressions |
| Enter / Shift + Enter in search | Go to the next or previous match |
| Drag / double-click / triple-click | Select text, a word or a line |
| Ctrl + C or Copy | Copy the selection as plain text |
| Ctrl + A / Escape | Select all text or clear the selection |
| Reload | Refresh a rebuilt document |

The viewer caches the visible pages and their immediate neighbors. It renders each page with a 2400-pixel limit on the long edge. Search and selection use the PDF text layer. Scanned images without embedded text require OCR first. Poppler supplies word boxes, so selection within a word is approximate. Reading order and spacing may differ in complex layouts. Password prompts, automatic refresh and remote projects are unsupported. Poppler runs as your user. Keep it updated and open trusted files.

## Verify the viewer

```sh
cargo check --locked -p image_viewer
cargo test --locked -p image_viewer pdf::
```

To test the layout, text parsing and renderer with Rust and Poppler, without building Zed, run the following from the repository root.

```sh
mkdir -p target
rustc --edition=2024 --test crates/image_viewer/src/pdf/layout.rs -o target/test-layout
target/test-layout
rustc --edition=2024 --test crates/image_viewer/src/pdf/text.rs -o target/test-text
target/test-text
rustc --edition=2024 --test crates/image_viewer/src/pdf/poppler.rs -o target/test-pdf
target/test-pdf
```

---

# Zed

[![Zed](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/zed-industries/zed/main/assets/badge/v0.json)](https://zed.dev)
[![CI](https://github.com/zed-industries/zed/actions/workflows/run_tests.yml/badge.svg)](https://github.com/zed-industries/zed/actions/workflows/run_tests.yml)

Welcome to Zed, a high-performance, multiplayer code editor from the creators of [Atom](https://github.com/atom/atom) and [Tree-sitter](https://github.com/tree-sitter/tree-sitter).

![Zed screenshot](./assets/readme/screenshot.png)

---

### Installation

On macOS, Linux, and Windows you can [download Zed directly](https://zed.dev/download) or install Zed via your local package manager ([macOS](https://zed.dev/docs/installation#macos)/[Linux](https://zed.dev/docs/linux#installing-via-a-package-manager)/[Windows](https://zed.dev/docs/windows#package-managers)).

Other platforms are not yet available:

- Web ([tracking discussion](https://github.com/zed-industries/zed/discussions/26195))

### Developing Zed

- [Building Zed for macOS](./docs/src/development/macos.md)
- [Building Zed for Linux](./docs/src/development/linux.md)
- [Building Zed for Windows](./docs/src/development/windows.md)

### Contributing

See [CONTRIBUTING.md](./CONTRIBUTING.md) for ways you can contribute to Zed.

Also... we're hiring! Check out our [jobs](https://zed.dev/jobs) page for open roles.

### Licensing

Zed source code is licensed primarily under GPL-3.0-or-later, with Apache-2.0 components where marked.

License information for third party dependencies must be correctly provided for CI to pass.

We use [`cargo-about`](https://github.com/EmbarkStudios/cargo-about) to automatically comply with open source licenses. If CI is failing, check the following:

- Is it showing a `no license specified` error for a crate you've created? If so, add `publish = false` under `[package]` in your crate's Cargo.toml.
- Is the error `failed to satisfy license requirements` for a dependency? If so, first determine what license the project has and whether this system is sufficient to comply with this license's requirements. If you're unsure, ask a lawyer. Once you've verified that this system is acceptable add the license's SPDX identifier to the `accepted` array in `script/licenses/zed-licenses.toml`.
- Is `cargo-about` unable to find the license for a dependency? If so, add a clarification field at the end of `script/licenses/zed-licenses.toml`, as specified in the [cargo-about book](https://embarkstudios.github.io/cargo-about/cli/generate/config.html#crate-configuration).

## Sponsorship

Zed is developed by **Zed Industries, Inc.**, a for-profit company.

If you’d like to financially support the project, you can do so via GitHub Sponsors.
Sponsorships go directly to Zed Industries and are used as general company revenue.
There are no perks or entitlements associated with sponsorship.
