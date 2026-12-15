# Zed PDF for Linux

Open a PDF next to your code, search with **Ctrl + F**, and copy text without leaving Zed. This unofficial fork of [Zed](https://github.com/zed-industries/zed) adds a read-only viewer for local PDF files.

**[Download v0.2.0](https://github.com/vlolodyacpp/zed-with-pdf-linux/releases/tag/v0.2.0)** · [Performance results](#pdf-performance) · [Keyboard and mouse controls](#controls) · [Build from source](#build-from-source)

## Resume reading

**Since v0.1.1** — Open a PDF, move to a page, then close and reopen the file. The viewer returns to the page shown in the toolbar, even after restarting Zed. Zoom resets to fit. Press **Home** to return to page one and clear the saved position.

The viewer stores the page number locally in Zed’s profile using an identifier derived from the absolute file path. The PDF stays unchanged. Files with the same name in different folders have independent positions. Moving or renaming a file gives it a new location. If a document gets shorter, the viewer opens its last page when the saved page is out of range.

## Linux downloads

Both packages target **x86-64 Linux with glibc 2.43 or newer**. Tested on Fedora 44 KDE. Check your version with `getconf GNU_LIBC_VERSION`. For older systems, build from source on your distribution.

| Package | How to launch |
| --- | --- |
| [AppImage](https://github.com/vlolodyacpp/zed-with-pdf-linux/releases/download/v0.2.0/Zed-PDF-0.2.0-x86_64.AppImage) | Run `chmod +x Zed-PDF-0.2.0-x86_64.AppImage` once, then double-click it or run `./Zed-PDF-0.2.0-x86_64.AppImage`. |
| [tar.gz](https://github.com/vlolodyacpp/zed-with-pdf-linux/releases/download/v0.2.0/Zed-PDF-0.2.0-x86_64.tar.gz) | Extract the archive and run `./Zed-PDF-0.2.0-x86_64/AppRun`. This option works without FUSE. |

If FUSE is unavailable, run `./Zed-PDF-0.2.0-x86_64.AppImage --appimage-extract-and-run`. On Fedora 44 we tested this mode and the extracted archive with a 38-page document. The regular FUSE mount could not be tested in the build environment.

Download [SHA256SUMS.txt](https://github.com/vlolodyacpp/zed-with-pdf-linux/releases/download/v0.2.0/SHA256SUMS.txt) into the same directory and run `sha256sum --ignore-missing -c SHA256SUMS.txt` before launching.

Install **Poppler** for either package. Use `sudo dnf install poppler-utils` on Fedora, `sudo apt install poppler-utils` on Debian and Ubuntu, or `sudo pacman -S poppler` on Arch. The viewer expects `pdfinfo`, `pdftocairo` and `pdftotext` with TSV support in `/usr/bin`. Zed also needs a Vulkan-capable graphics driver.

The launcher keeps application data in `$XDG_DATA_HOME/zed-pdf` (default `~/.local/share/zed-pdf`). Set `ZED_PDF_DATA_DIR` to override it. Both packages use the same launcher. Install updates from this fork’s [releases](https://github.com/vlolodyacpp/zed-with-pdf-linux/releases).

## PDF performance

**5.3× faster highlight calculations and 51% lower peak memory during text indexing** on a 760-page test document. The viewer reads Poppler output line by line and uses binary search to skip matches outside each visible page.

| Median of five runs per revision | [Before](https://github.com/vlolodyacpp/zed-with-pdf-linux/commit/cf5e8764c3cdcefb7669de71699a4129137ca95b) | [Optimized](https://github.com/vlolodyacpp/zed-with-pdf-linux/commit/76fc5412f72f87aa7325c6d87d49030b2fc3c3c2) |
| --- | ---: | ---: |
| Compute highlight rectangles for 1,000 page requests | 94.31 ms | 17.69 ms |
| Peak resident memory of the Rust indexing process | 37.24 MiB | 18.37 MiB |

The test combines 20 copies of the 38-page bzip2 manual. Searching for the lowercase letter `e` produced 134,540 matches. Both versions generated 177,118 rectangles across 1,000 page requests. All ten runs returned the same SHA-256 digest for the extracted text and page-by-page highlight data, with coordinates rounded to 0.001 PDF points.

These measurements cover the PDF text routines in isolation. Timing starts after matching and excludes rendering, GPU work and editor startup. Memory uses Linux `VmHWM` immediately after indexing in a fresh process, excluding the Poppler subprocess. Results vary with the document and hardware.

[Raw results for all ten runs](script/pdf-linux/results.json) · [Benchmark driver](script/pdf-linux/benchmark.py) · [Rust measurement code](script/pdf-linux/benchmark.rs)

<details>
<summary>Reproduce the benchmark</summary>

Measured on Fedora 44 x86-64, Intel Core i5-1335U, Rust 1.100.1 with `-O`, Poppler 26.01.0 and `bzip2-devel-1.0.8-23.fc44`. The JSON includes the original PDF checksum. The driver reads both pinned revisions from local Git history, builds standalone executables and alternates run order.

Use a checkout containing both commits, Python 3, Rust and Poppler with `pdfunite`. On Fedora, `bzip2-devel` provides the sample PDF.

```sh
git clone --depth 25 https://github.com/vlolodyacpp/zed-with-pdf-linux.git
cd zed-with-pdf-linux
RUSTUP_TOOLCHAIN=stable python3 script/pdf-linux/benchmark.py /usr/share/doc/bzip2-devel/manual.pdf
```

</details>

## LaTeX Live Preview

**New in v0.2.0.** Open a local `.tex` file in a trusted workspace. Click **LaTeX Preview** in the editor toolbar or press **Ctrl+K**, then **V**. Keep editing on the left while the PDF updates on the right after a 400 ms pause plus compilation and rendering time. The preview includes unsaved edits to open source files. The current PDF stays visible while the new visible pages are prepared. Pages reuse their existing image when the raster output is identical.

Open the project folder for multi-file documents. The preview recognizes `% !TeX root = ../main.tex`, standalone documents and the closest `main.tex` in the project. Run **LaTeX: Choose Main File** to select a different entry point.

Install TeX Live and Poppler. The preview defaults to **pdfLaTeX** and also offers **XeLaTeX** and **LuaLaTeX**. The first successful compilation enables **Save PDF As…**. The preview keeps the previous PDF visible when compilation fails. Use **Go to error** when TeX reports a file and line number.

The build writes its output to a temporary directory. It runs extra passes for cross-references and the table of contents when TeX requests them. Bibliography tools and SyncTeX are outside the current preview.

## Controls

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

The viewer caches the visible pages and their immediate neighbors. It renders each page with a 2400-pixel limit on the long edge. Search and selection use the PDF text layer. Scanned images without embedded text require OCR first. Poppler supplies word boxes, so selection within a word is approximate. Reading order and spacing may differ in complex layouts. Password prompts and remote projects are unsupported. PDFs generated by external commands can be refreshed with Reload. Poppler runs as your user. Keep it updated and open trusted files.

## Build from source

Follow [Zed’s Linux build guide](docs/src/development/linux.md) for the system dependencies, install Poppler and run the following from the repository root.

```sh
cargo run --locked -p zed -- /absolute/path/to/document.pdf
```

For optimized packages, see the [v0.2.0 build instructions](script/pdf-linux/README.md). The editor and CLI are based on Zed 1.34.0, with the upstream development channel retained.

## Verify the viewer

The image viewer test suite covers PDF page restoration, immediate reopening, separate file paths, saving on exit and reopening a shortened document. LaTeX tests cover compilation with unsaved edits, reuse of unchanged page images and saving with Ctrl + S after opening the preview. One GPUI test simulates selecting Cyrillic text with the mouse, copying it with Ctrl + C and navigating between matches on different pages.

```sh
cargo check --locked -p image_viewer
cargo test --locked -p image_viewer --lib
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

## Credits and licensing

Zed is developed by [Zed Industries and contributors](https://github.com/zed-industries/zed). This community fork is independent of Zed Industries. Zed and its logos are trademarks of Zed Industries, Inc. We modified Zed on 14–15 December 2026 to add PDF viewing, page restoration and LaTeX Live Preview on Linux. The source is primarily [GPL-3.0-or-later](LICENSE-GPL), with [Apache-2.0](LICENSE-APACHE) components where marked. The release packages include third-party notices in `licenses/`.
