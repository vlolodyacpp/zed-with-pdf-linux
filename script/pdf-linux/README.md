# Packaging Zed PDF 0.1.0

Run from the repository root on x86-64 Linux. The first release used the editor and CLI sources at `76fc541`, Rust 1.100.1, Fedora 44, LLVM lld and Zed’s `release-fast` profile at optimization level 2. The release commit adds documentation and scripts. Keep the upstream Linux build dependencies installed along with Python 3, GNU binutils, desktop-file-utils and squashfs-tools with Zstandard support.

1. Install `cargo-about` 0.8.2 on PATH, for example with `cargo install cargo-about --version 0.8.2 --locked`.
2. Run `RUSTUP_TOOLCHAIN=stable bash script/pdf-linux/build.sh`. This generates third-party notices before building the editor and CLI.
3. Place the [AppImage x86-64 runtime](https://github.com/AppImage/type2-runtime/releases/tag/continuous) and its [license](https://github.com/AppImage/type2-runtime/blob/fedfad51acc2860b2916a1eef32ba4a500ff31ef/LICENSE) in a directory called `tools` as `runtime-x86_64` and `LICENSE-AppImage`. The script checks SHA-256 against the runtime published on 2026-10-19 from commit `fedfad51acc2860b2916a1eef32ba4a500ff31ef`. The continuous release can change. If it has moved, the original runtime can also be recovered from a verified v0.1.0 AppImage with `head -c 944632 Zed-PDF-0.1.0-x86_64.AppImage > tools/runtime-x86_64`.
4. Run `bash script/pdf-linux/package.sh tools dist`. Verify with `(cd dist && sha256sum -c SHA256SUMS.txt)`.

The launcher runs the bundled editor directly. Both formats use system graphics libraries and Poppler. Test with a separate data directory and a local PDF before publishing. The benchmark scripts read the two pinned commits from Git history and require a Git checkout.
