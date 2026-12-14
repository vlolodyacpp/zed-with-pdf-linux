#!/usr/bin/env bash
# Run from the repository root. Put cargo-about 0.8.2 on PATH first.
set -euo pipefail
export ZED_BUNDLE=true
export RELEASE_VERSION=1.34.0
export CARGO_PROFILE_RELEASE_FAST_DEBUG=0
export CARGO_PROFILE_RELEASE_FAST_OPT_LEVEL=2
export CARGO_PROFILE_RELEASE_FAST_STRIP=symbols
export CARGO_PROFILE_RELEASE_FAST_CODEGEN_UNITS=32
export RUSTFLAGS="-C symbol-mangling-version=v0 --cfg tokio_unstable --remap-path-prefix=$HOME=/build -C link-arg=-fuse-ld=lld"
cargo-about --version | grep -F '0.8.2'
notices=$(mktemp)
trap 'rm -f -- "$notices"' EXIT
cargo-about generate --locked --target x86_64-unknown-linux-gnu \
  -c script/licenses/zed-licenses.toml script/licenses/template.md.hbs > "$notices"
python3 - "$notices" <<'PY'
import html
import sys
from pathlib import Path

assets = Path("assets")
themes = (assets / "themes/LICENSES").read_text()
icons = (assets / "icons/LICENSES").read_text()
code = html.unescape(Path(sys.argv[1]).read_text())
(assets / "licenses.md").write_text(
    f"# Theme licenses\n\n{themes}\n# Icon licenses\n\n{icons}\n# Code licenses\n\n{code}"
)
PY
cargo build --profile release-fast --locked -j "${JOBS:-2}" -p zed --bin zed -p cli --bin cli
