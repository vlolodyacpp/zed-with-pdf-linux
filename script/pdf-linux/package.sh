#!/usr/bin/env bash
# Run from the project root with the verified AppImage runtime and its license.
set -euo pipefail
tools=$(realpath "${1:?Pass a directory containing runtime-x86_64 and LICENSE-AppImage}")
dest=$(realpath -m "${2:-dist}")
version=0.2.0
name="Zed-PDF-$version-x86_64"
mkdir -p "$dest"
test -s assets/licenses.md
echo "617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46  $tools/runtime-x86_64" | sha256sum -c -
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
app="$stage/$name"
mkdir -p "$app/usr/bin" "$app/usr/libexec" "$app/licenses"
install -m755 target/release-fast/zed "$app/usr/libexec/zed-editor"
install -m755 target/release-fast/cli "$app/usr/bin/zed"
strip --strip-unneeded "$app/usr/libexec/zed-editor"
# Rust's remap-path-prefix does not cover __FILE__ in C dependencies.
# Keep diagnostic strings the same length so embedded offsets remain valid.
python3 - "$app/usr/libexec/zed-editor" <<'PYTHON'
import mmap
import os
import sys

prefix = os.fsencode(os.path.expanduser("~")) + b"/.cargo/"
with open(sys.argv[1], "r+b") as binary:
    with mmap.mmap(binary.fileno(), 0) as data:
        start = data.find(prefix)
        while start >= 0:
            end = start + len(prefix)
            data[start:end] = b"/build/".ljust(len(prefix), b"/")
            start = data.find(prefix, end)
PYTHON
cp LICENSE-GPL LICENSE-APACHE assets/licenses.md "$tools/LICENSE-AppImage" "$app/licenses"
cp assets/fonts/ibm-plex-sans/license.txt "$app/licenses/IBM-Plex.txt"
cp assets/fonts/lilex/OFL.txt "$app/licenses/Lilex.txt"
cp crates/zed/resources/app-icon-dev.png "$app/zed-pdf.png"
ln -s zed-pdf.png "$app/.DirIcon"
cat > "$app/zed-pdf.desktop" <<'DESKTOP'
[Desktop Entry]
Name=Zed PDF (unofficial)
Comment=Edit code and read local PDFs
Exec=AppRun %F
Icon=zed-pdf
Type=Application
Categories=Development;IDE;
Terminal=false
MimeType=application/pdf;text/plain;
DESKTOP
desktop-file-validate "$app/zed-pdf.desktop"
cat > "$app/AppRun" <<'LAUNCH'
#!/bin/sh
set -eu
root=$(dirname "$(readlink -f "$0")")
if [ "${1-}" = "--version" ]; then
    echo 'Zed PDF 0.2.0 (Linux x86_64, Zed 1.34.0)'
    exit 0
fi
export ZED_UPDATE_EXPLANATION='Download Zed PDF updates from https://github.com/vlolodyacpp/zed-with-pdf-linux/releases'
data="${ZED_PDF_DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/zed-pdf}"
exec "$root/usr/libexec/zed-editor" --user-data-dir "$data" "$@"
LAUNCH
chmod 755 "$app/AppRun"
cat > "$app/README.txt" <<'INFO'
Zed PDF 0.2.0 for x86_64 Linux
Requires glibc 2.43 or later. Tested on Fedora 44.
Unofficial fork of Zed, modified 14-15 December 2026 to add PDF viewing, page restoration and LaTeX Live Preview.
Distributed under GPL-3.0-or-later with Apache-2.0 components where marked.
Zed and its logos are trademarks of Zed Industries, Inc.
Run ./AppRun or ./AppRun /path/to/document.pdf.
For PDF support install poppler-utils (Fedora, Debian, Ubuntu) or poppler (Arch).
The viewer uses /usr/bin/pdfinfo, pdftocairo and pdftotext with TSV support.
Ctrl+F searches, Ctrl+wheel zooms, Ctrl+C copies the selected text.
Reopening a PDF restores its page by file path. Press Home to reset it.
Install TeX Live for LaTeX Live Preview. Open a .tex file in a trusted workspace
and click LaTeX Preview or press Ctrl+K, then V.
The launcher uses a separate data directory, configurable via ZED_PDF_DATA_DIR.
Updates, source code and build instructions:
https://github.com/vlolodyacpp/zed-with-pdf-linux/tree/v0.2.0
AppImage runtime source:
https://github.com/AppImage/type2-runtime/tree/fedfad51acc2860b2916a1eef32ba4a500ff31ef
See licenses/ for licenses and third-party notices.
INFO
tar -C "$stage" --owner=0 --group=0 --numeric-owner -czf "$dest/$name.tar.gz" "$name"
mksquashfs "$app" "$stage/payload" -noappend -all-root -processors 2 -no-progress -comp zstd -Xcompression-level 15 -b 131072
cat "$tools/runtime-x86_64" "$stage/payload" > "$dest/$name.AppImage"
chmod 755 "$dest/$name.AppImage"
cd "$dest"
sha256sum "$name.AppImage" "$name.tar.gz" > SHA256SUMS.txt
sha256sum -c SHA256SUMS.txt
