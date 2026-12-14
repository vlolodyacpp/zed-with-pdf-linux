use std::{path::Path, process::Command};

fn run(command: &mut Command, path: &Path) -> Result<Vec<u8>, String> {
    let output = command.env("LC_ALL", "C").output().map_err(|error| {
        format!(
            "Cannot start {}. Install poppler-utils. {error}",
            command.get_program().to_string_lossy()
        )
    })?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Cannot read {}. {}",
            path.display(),
            message.trim().chars().take(300).collect::<String>()
        ));
    }
    Ok(output.stdout)
}

pub fn sizes(path: &Path) -> Result<Vec<(f32, f32)>, String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("Open a local PDF file to preview it.".into());
    }
    let data = run(
        Command::new("/usr/bin/pdfinfo")
            .args(["-f", "1", "-l", "2147483647"])
            .arg(path),
        path,
    )?;
    let text = String::from_utf8_lossy(&data);
    let count = text
        .lines()
        .find_map(|line| line.strip_prefix("Pages:")?.trim().parse::<usize>().ok())
        .filter(|count| *count > 0)
        .ok_or("Cannot determine the PDF page count.")?;
    let mut sizes = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_ascii_whitespace();
        if fields.next() != Some("Page") {
            continue;
        }
        let number = fields.next().and_then(|s| s.parse::<usize>().ok());
        match fields.next() {
            Some("size:") if number == Some(sizes.len() + 1) => {
                let dimension = |s: Option<&str>| {
                    s.and_then(|value| value.parse::<f32>().ok())
                        .filter(|v| v.is_finite() && *v > 0.)
                        .ok_or("Invalid PDF page size.")
                };
                let width = dimension(fields.next())?;
                fields.next();
                let height = dimension(fields.next())?;
                sizes.push((width, height));
            }
            Some("rot:")
                if number == Some(sizes.len()) && matches!(fields.next(), Some("90" | "270")) =>
            {
                if let Some((width, height)) = sizes.last_mut() {
                    std::mem::swap(width, height);
                }
            }
            _ => {}
        }
    }
    if sizes.len() != count {
        return Err("Cannot read all PDF page sizes.".into());
    }
    Ok(sizes)
}

pub fn render(path: &Path, number: usize) -> Result<Vec<u8>, String> {
    let page = number.to_string();
    // Bound the longest side even for oversized drawings. Stdout avoids temporary files.
    let png = run(
        Command::new("/usr/bin/pdftocairo")
            .args([
                "-png",
                "-singlefile",
                "-cropbox",
                "-scale-to",
                "2400",
                "-f",
                &page,
                "-l",
                &page,
            ])
            .arg(path)
            .arg("-"),
        path,
    )?;
    let Some([a, b, c, d, e, f, g, h]) = png.get(16..24) else {
        return Err("Poppler returned an incomplete image.".into());
    };
    let width = u32::from_be_bytes([*a, *b, *c, *d]);
    let height = u32::from_be_bytes([*e, *f, *g, *h]);
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || width == 0 || height == 0 {
        return Err("Invalid PDF page image.".into());
    }
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    #[test]
    fn renders_local_pages_and_handles_replacement() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("zed-pdf-test-{}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|error| error.to_string())?;
        let path = dir.join("-пример $(test).PDF");
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = String::from("xref\n0 5\n0000000000 65535 f \n");
        for (index, object) in [
            "/Type /Catalog /Pages 2 0 R",
            "/Type /Pages /Kids [3 0 R 4 0 R] /Count 2",
            "/Type /Page /Parent 2 0 R /Resources << >> /MediaBox [0 0 100 200]",
            "/Type /Page /Parent 2 0 R /Resources << >> /MediaBox [0 0 200 100]",
        ]
        .iter()
        .enumerate()
        {
            writeln!(offsets, "{:010} 00000 n ", pdf.len()).expect("write to string");
            writeln!(pdf, "{} 0 obj\n<< {object} >>\nendobj", index + 1).expect("write to string");
        }
        let start = pdf.len();
        write!(
            pdf,
            "{offsets}trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
        )
        .expect("write to string");
        std::fs::write(&path, pdf).map_err(|error| error.to_string())?;
        assert_eq!(sizes(&path)?, vec![(100., 200.), (200., 100.)]);
        let first = render(&path, 1)?;
        let last = render(&path, 2)?;
        assert_eq!(first.get(16..20), Some(1200u32.to_be_bytes().as_slice()));
        assert_eq!(last.get(16..20), Some(2400u32.to_be_bytes().as_slice()));
        std::fs::write(&path, b"invalid").map_err(|error| error.to_string())?;
        assert!(sizes(&path).is_err());
        std::fs::remove_file(&path).map_err(|error| error.to_string())?;
        assert!(sizes(&path).is_err());
        std::fs::remove_dir(dir).map_err(|error| error.to_string())
    }
}

pub fn text(path: &Path) -> Result<Vec<u8>, String> {
    run(
        Command::new("/usr/bin/pdftotext")
            .args(["-tsv", "-cropbox", "-r", "72", "-enc", "UTF-8"])
            .arg(path)
            .arg("-"),
        path,
    )
}
