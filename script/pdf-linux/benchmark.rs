// benchmark.py inserts the loader expression and modules for each pinned commit.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    let path = std::path::Path::new(&args[1]);
    let pages = poppler::sizes(path)?.len();
    let layer = LOAD_LAYER?;
    let status = std::fs::read_to_string("/proc/self/status")?;
    let peak = status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or("VmHWM unavailable")?;
    let matches = layer
        .source
        .match_indices("e")
        .map(|(i, _)| i..i + 1)
        .collect();
    let state = TextState {
        layer: Arc::new(layer),
        matches,
        ..Default::default()
    };
    let start = Instant::now();
    let mut total = 0;
    for i in 0..1000 {
        total += black_box(state.highlights(i % pages)).len();
    }
    let elapsed = start.elapsed().as_micros();
    // Check the output separately, outside the timed region. Quantize coordinates
    // to 0.001 PDF points to tolerate ordinary f32 rounding.
    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[2])?);
    out.write_all(state.layer.source.as_bytes())?;
    for page in 0..pages {
        for (rect, color) in state.highlights(page) {
            out.write_all(&page.to_le_bytes())?;
            out.write_all(&color.to_le_bytes())?;
            for value in [rect.left, rect.top, rect.width, rect.height] {
                out.write_all(&((value * 1000.).round() as i64).to_le_bytes())?;
            }
        }
    }
    out.flush()?;
    println!("{pages} {} {total} {peak} {elapsed}", state.matches.len());
    Ok(())
}
