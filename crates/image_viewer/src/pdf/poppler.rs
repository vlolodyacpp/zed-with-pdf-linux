use std::{path::Path, process::Command};

pub struct Page {
    pub number: u32,
    pub count: u32,
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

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

pub fn render(path: &Path, requested: u32, count: Option<u32>) -> Result<Page, String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("Open a local PDF file to preview it.".into());
    }
    let count = match count {
        Some(count) if count > 0 => count,
        _ => {
            let info = run(Command::new("/usr/bin/pdfinfo").arg(path), path)?;
            String::from_utf8_lossy(&info)
                .lines()
                .find_map(|line| line.strip_prefix("Pages:")?.trim().parse::<u32>().ok())
                .filter(|count| *count > 0)
                .ok_or("Cannot determine the PDF page count.")?
        }
    };
    let number = requested.clamp(1, count);
    let page = number.to_string();
    // Bound the longest side even for oversized drawings. Stdout avoids temporary files.
    let png = run(
        Command::new("/usr/bin/pdftocairo")
            .args([
                "-png",
                "-singlefile",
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
    Ok(Page {
        number,
        count,
        png,
        width,
        height,
    })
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
        let first = render(&path, 0, None)?;
        assert_eq!(
            (first.number, first.count, first.width, first.height),
            (1, 2, 1200, 2400)
        );
        let last = render(&path, 3, Some(first.count))?;
        assert_eq!((last.number, last.width, last.height), (2, 2400, 1200));
        std::fs::write(&path, b"invalid").map_err(|error| error.to_string())?;
        assert!(render(&path, 1, None).is_err());
        std::fs::remove_file(&path).map_err(|error| error.to_string())?;
        assert!(render(&path, 1, None).is_err());
        std::fs::remove_dir(dir).map_err(|error| error.to_string())
    }
}
