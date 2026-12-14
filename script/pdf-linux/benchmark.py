"""Compare two pinned PDF text implementations without linking the Zed UI."""
import argparse
import hashlib
import json
from pathlib import Path
import statistics
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
REVISIONS = {
    "before": "cf5e8764c3cdcefb7669de71699a4129137ca95b",
    "after": "76fc5412f72f87aa7325c6d87d49030b2fc3c3c2",
}


def run(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def build(folder, version):
    def source(module):
        return run("git", "show", f"{REVISIONS[version]}:crates/image_viewer/src/pdf/{module}.rs")

    # Keep the original highlights method. Replace the unused GPUI task handle
    # so both implementations can be compiled with rustc and the standard library.
    search = source("search")
    state = search[search.index("#[derive(Default)]"):search.index("impl PdfView")]
    state = state.replace("pub(super)", "pub").replace("Option<Task<()>>", "Option<()>")
    load = ("poppler::text(path).map(|data| TextLayer::parse(&String::from_utf8_lossy(&data), pages))"
            if version == "before" else "TextLayer::load(path, pages)")
    program = "\n".join([
        "use std::{sync::Arc, ops::Range, time::Instant, hint::black_box, io::Write};",
        "mod text {", source("text"), "}", "use text::{TextLayer, Rect};",
        "mod poppler {", source("poppler"), "}", state,
        Path(__file__).with_name("benchmark.rs").read_text().replace("LOAD_LAYER", load),
    ])
    src = folder / f"{version}.rs"
    src.write_text(program)
    run("rustc", "--edition=2024", "-O", "-Awarnings", src, "-o", folder / version)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manual", type=Path, nargs="?",
                        default=Path("/usr/share/doc/bzip2-devel/manual.pdf"))
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    manual = args.manual.resolve(strict=True)
    report = {
        "input_sha256": hashlib.sha256(manual.read_bytes()).hexdigest(),
        "rust": run("rustc", "--version"),
        "poppler": subprocess.run(["/usr/bin/pdftotext", "-v"], capture_output=True,
                                  text=True, check=True).stderr.splitlines()[0],
        "revisions": REVISIONS,
        "repetitions": 20,
        "page_calls": 1000,
        "query": "e",
        "runs": [],
    }
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        pdf = folder / "document.pdf"
        output = folder / "output.bin"
        run("pdfunite", *([manual] * report["repetitions"]), pdf)
        for version in REVISIONS:
            build(folder, version)
        for number in range(args.runs):
            order = list(REVISIONS)
            if number % 2:
                order.reverse()
            for version in order:
                data = run(folder / version, pdf, output)
                pages, matches, boxes, peak, elapsed = map(int, data.split())
                if matches == 0 or boxes == 0:
                    raise RuntimeError("Use a text PDF with matches for 'e'")
                check = dict(pages=pages, matches=matches, boxes=boxes,
                             output_sha256=hashlib.sha256(output.read_bytes()).hexdigest())
                if report.setdefault("verified", check) != check:
                    raise RuntimeError("Extracted text or highlight output changed")
                report["runs"].append(dict(version=version, peak_kib=peak, highlight_us=elapsed))
    report["medians"] = {
        version: {key: statistics.median(r[key] for r in report["runs"] if r["version"] == version)
                  for key in ("peak_kib", "highlight_us")} for version in REVISIONS
    }
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
