use std::{
    io::{BufRead, BufReader},
    ops::Range,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    fn distance(self, x: f32, y: f32) -> f32 {
        let dx = (x - self.left).clamp(0., self.width) + self.left - x;
        let dy = (y - self.top).clamp(0., self.height) + self.top - y;
        dx * dx + 4. * dy * dy
    }
}

struct Word {
    bytes: Range<usize>,
    page: usize,
    bounds: Rect,
}

#[derive(Default)]
pub struct TextLayer {
    pub source: String,
    words: Vec<Word>,
}

impl TextLayer {
    pub fn load(path: &Path, page_count: usize) -> Result<Self, String> {
        let mut child = Command::new("/usr/bin/pdftotext")
            .env("LC_ALL", "C")
            .args(["-tsv", "-cropbox", "-r", "72", "-enc", "UTF-8"])
            .arg(path)
            .arg("-")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Cannot start pdftotext. Install poppler-utils. {error}"))?;
        // Drop the pipe before waiting even if a read failed, so Poppler cannot block writing to it.
        let result = child
            .stdout
            .take()
            .ok_or_else(|| "Missing pdftotext output".to_owned())
            .and_then(|pipe| {
                Self::read(BufReader::new(pipe), page_count).map_err(|error| error.to_string())
            });
        let status = child.wait().map_err(|error| error.to_string())?;
        if !status.success() {
            return Err(format!("Text extraction failed ({status})"));
        }
        result
    }

    #[cfg(test)]
    pub fn parse(tsv: &str, page_count: usize) -> Self {
        Self::read(tsv.as_bytes(), page_count).expect("read TSV fixture")
    }

    fn read(mut reader: impl BufRead, page_count: usize) -> std::io::Result<Self> {
        let mut layer = Self::default();
        let mut new_line = true;
        let mut buffer = String::new();
        loop {
            buffer.clear();
            if reader.read_line(&mut buffer)? == 0 {
                break;
            }
            let row = buffer.trim_end_matches(['\n', '\r']);
            let mut fields = row.splitn(12, '\t');
            match fields.next() {
                Some("4") => {
                    new_line = true;
                    continue;
                }
                Some("5") => {}
                _ => continue,
            }
            let Some(page) = fields
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|n| *n > 0 && *n <= page_count)
                .map(|n| n - 1)
            else {
                continue;
            };
            // Poppler TSV columns 2 through 5 hold block, line and word identifiers.
            fields.nth(3);
            let mut coordinate = || fields.next()?.parse::<f32>().ok().filter(|n| n.is_finite());
            let (Some(left), Some(top), Some(width), Some(height)) =
                (coordinate(), coordinate(), coordinate(), coordinate())
            else {
                continue;
            };
            let Some(text) = fields.nth(1).filter(|text| !text.is_empty()) else {
                continue;
            };
            if width <= 0. || height <= 0. {
                continue;
            }
            if let Some(last) = layer.words.last() {
                if page < last.page {
                    continue;
                }
                if last.page != page {
                    layer.source.push_str("\n\n");
                } else {
                    layer.source.push(if new_line { '\n' } else { ' ' });
                }
            }
            new_line = false;
            let start = layer.source.len();
            layer.source.push_str(text);
            layer.words.push(Word {
                bytes: start..layer.source.len(),
                page,
                bounds: Rect {
                    left,
                    top,
                    width,
                    height,
                },
            });
        }
        Ok(layer)
    }

    pub fn page_range(&self, page: usize) -> Option<Range<usize>> {
        let start = self.words.partition_point(|word| word.page < page);
        let end = self.words.partition_point(|word| word.page <= page);
        if start == end {
            return None;
        }
        Some(self.words.get(start)?.bytes.start..self.words.get(end - 1)?.bytes.end)
    }

    pub fn hit(&self, page: usize, x: f32, y: f32, clicks: usize) -> Option<Range<usize>> {
        let start = self.words.partition_point(|word| word.page < page);
        let end = self.words.partition_point(|word| word.page <= page);
        let word = self
            .words
            .get(start..end)?
            .iter()
            .min_by(|a, b| a.bounds.distance(x, y).total_cmp(&b.bounds.distance(x, y)))?;
        if clicks >= 3 {
            let left = self
                .source
                .get(..word.bytes.start)?
                .rfind('\n')
                .map_or(0, |byte| byte + 1);
            let right = self
                .source
                .get(word.bytes.end..)?
                .find('\n')
                .map_or(self.source.len(), |byte| word.bytes.end + byte);
            return Some(left..right);
        }
        if clicks == 2 {
            return Some(word.bytes.clone());
        }
        let text = self.source.get(word.bytes.clone())?;
        // TSV supplies word boxes. Interpolate between Unicode characters within each word.
        let fraction = ((x - word.bounds.left) / word.bounds.width).clamp(0., 1.);
        let character = (fraction * text.chars().count() as f32).round() as usize;
        let byte = word.bytes.start
            + text
                .char_indices()
                .nth(character)
                .map_or(text.len(), |(index, _)| index);
        Some(byte..byte)
    }

    pub fn boxes(&self, range: Range<usize>) -> impl Iterator<Item = (usize, Rect)> + '_ {
        let start = self
            .words
            .partition_point(|word| word.bytes.end <= range.start);
        self.words
            .iter()
            .skip(start)
            .take_while(move |word| word.bytes.start < range.end)
            .filter_map(move |word| {
                let text = self.source.get(word.bytes.clone())?;
                let from = range.start.max(word.bytes.start);
                let to = range.end.min(word.bytes.end);
                if from >= to {
                    return None;
                }
                if from == word.bytes.start && to == word.bytes.end {
                    return Some((word.page, word.bounds));
                }
                let unit = word.bounds.width / text.chars().count() as f32;
                Some((
                    word.page,
                    Rect {
                        left: word.bounds.left
                            + unit
                                * self.source.get(word.bytes.start..from)?.chars().count() as f32,
                        width: unit * self.source.get(from..to)?.chars().count() as f32,
                        ..word.bounds
                    },
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TextLayer {
        TextLayer::parse(
            concat!(
                "5\t1\t0\t0\t0\t0\t10\t10\t60\t12\t100\tПривет\n",
                "5\t1\t0\t0\t0\t1\t80\t10\t30\t12\t100\tмир\n",
                "4\t1\n5\t1\t0\t0\t1\t0\t10\t30\t30\t12\t100\tPDF\n",
                "5\t3\t0\t0\t0\t0\t10\t10\t30\t12\t100\tZed\n"
            ),
            3,
        )
    }

    #[test]
    fn unicode_selection_and_line_breaks() {
        let text = sample();
        assert_eq!(text.source, "Привет мир\nPDF\n\nZed");
        let start = text.hit(0, 30., 15., 1).expect("start").start;
        let end = text.hit(0, 90., 15., 1).expect("end").end;
        assert_eq!(text.source.get(start..end), Some("ивет м"));
        let rects: Vec<_> = text.boxes(start..end).collect();
        assert_eq!(rects.len(), 2);
        assert_eq!(rects.first().expect("highlight").1.left, 30.);
        assert_eq!(rects.last().expect("highlight").1.width, 10.);
        assert_eq!(
            text.source.get(text.hit(0, 88., 15., 2).expect("word")),
            Some("мир")
        );
        assert_eq!(
            text.source.get(text.hit(0, 88., 15., 3).expect("line")),
            Some("Привет мир")
        );
    }

    #[test]
    fn empty_pages_and_multiple_pages() {
        let text = sample();
        assert!(text.hit(1, 25., 15., 1).is_none());
        assert!(text.page_range(1).is_none());
        assert_eq!(
            text.source.get(text.page_range(2).expect("page")),
            Some("Zed")
        );
        assert_eq!(
            text.boxes(0..text.source.len())
                .map(|(p, _)| p)
                .collect::<Vec<_>>(),
            [0, 0, 0, 2]
        );
        assert!(TextLayer::parse("5\tbad\n1\t1", 1).source.is_empty());
    }
}
