use super::{DocumentLayout, PdfSource, poppler};
use crate::pdf::PageImage;
use anyhow::{Context as _, Result};
use futures::{FutureExt as _, select};
use gpui::{BackgroundExecutor, Image, ImageFormat, SvgRenderer};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ffi::{OsStr, OsString},
    fs,
    ops::Range,
    os::unix::fs::symlink,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use util::command::new_command;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Engine {
    #[default]
    Pdf,
    Xe,
    Lua,
}

impl Engine {
    pub(super) const ALL: [Self; 3] = [Self::Pdf, Self::Xe, Self::Lua];

    pub(super) fn executable(self) -> &'static str {
        match self {
            Self::Pdf => "pdflatex",
            Self::Xe => "xelatex",
            Self::Lua => "lualatex",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Pdf => "pdfLaTeX",
            Self::Xe => "XeLaTeX",
            Self::Lua => "LuaLaTeX",
        }
    }
}

pub(super) struct Input {
    pub(super) directory: PathBuf,
    pub(super) main: PathBuf,
    pub(super) overlays: BTreeMap<PathBuf, Vec<u8>>,
    pub(super) engine: Engine,
    pub(super) page: usize,
    pub(super) visible: Range<usize>,
    pub(super) cached_images: BTreeMap<usize, u64>,
}

pub(super) struct Output {
    pub(super) source: PdfSource,
    pub(super) layout: DocumentLayout,
    pub(super) dependencies: BTreeSet<PathBuf>,
    pub(super) pages: BTreeMap<usize, PageUpdate>,
}

pub(super) enum PageUpdate {
    Unchanged(u64),
    Rendered(PageImage),
}

pub(super) struct Diagnostic {
    pub(super) message: String,
    pub(super) location: Option<(PathBuf, u32)>,
}

fn mirror(source: &Path, destination: &Path, overlays: &BTreeMap<PathBuf, &[u8]>) -> Result<()> {
    fs::create_dir(destination)?;
    let mut entries = BTreeSet::new();
    for entry in fs::read_dir(source)? {
        entries.insert(entry?.file_name());
    }
    for name in overlays.keys().filter_map(|path| path.components().next()) {
        if let Component::Normal(name) = name {
            entries.insert(name.to_os_string());
        }
    }
    for name in entries {
        let original = source.join(&name);
        let mirrored = destination.join(&name);
        if let Some(text) = overlays.get(Path::new(&name)) {
            fs::write(mirrored, text)?;
        } else {
            let nested: BTreeMap<_, _> = overlays
                .iter()
                .filter_map(|(path, text)| {
                    let relative = path.strip_prefix(&name).ok()?;
                    (!relative.as_os_str().is_empty()).then(|| (relative.to_owned(), *text))
                })
                .collect();
            if nested.is_empty() {
                symlink(original, mirrored)?;
            } else {
                mirror(&original, &mirrored, &nested)?;
            }
        }
    }
    Ok(())
}

fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn original_path(path: &Path, cwd: &Path, mirrored: &Path, root: &Path) -> Option<PathBuf> {
    let absolute = normalize(&cwd.join(path));
    if let Ok(relative) = absolute.strip_prefix(mirrored) {
        Some(root.join(relative))
    } else if absolute.starts_with(root) {
        Some(absolute)
    } else {
        None
    }
}

fn diagnostic(lines: &VecDeque<String>, cwd: &Path, mirrored: &Path, root: &Path) -> Diagnostic {
    for line in lines.iter().rev() {
        if let Some((path, remainder)) = line.split_once(':')
            && let Some((number, message)) = remainder.split_once(':')
            && let Ok(number) = number.parse::<u32>()
            && let Some(path) = original_path(Path::new(path), cwd, mirrored, root)
        {
            return Diagnostic {
                message: format!(
                    "{}:{number} {}",
                    path.file_name().unwrap_or_default().to_string_lossy(),
                    message.trim()
                ),
                location: Some((path, number)),
            };
        }
    }
    let message = lines
        .iter()
        .rev()
        .find(|line| line.starts_with("! "))
        .or_else(|| lines.iter().rev().find(|line| !line.trim().is_empty()))
        .cloned()
        .unwrap_or_else(|| "LaTeX did not produce a PDF.".to_owned());
    Diagnostic {
        message,
        location: None,
    }
}

async fn compile(
    mut input: Input,
    renderer: SvgRenderer,
) -> Result<std::result::Result<Output, Diagnostic>> {
    let temporary = Arc::new(tempfile::Builder::new().prefix("zed-latex-").tempdir()?);
    let mirrored = temporary.path().join("source");
    let output_dir = temporary.path().join("output");
    let relative_main = input.main.strip_prefix(&input.directory)?;
    if !input.overlays.contains_key(relative_main) {
        let source = fs::read(&input.main).context("Could not read the main LaTeX file")?;
        input.overlays.insert(relative_main.to_owned(), source);
    }
    let overlays = input
        .overlays
        .iter()
        .map(|(path, text)| (path.clone(), text.as_slice()))
        .collect();
    mirror(&input.directory, &mirrored, &overlays)
        .context("Could not prepare a temporary copy of the LaTeX sources")?;
    fs::create_dir(&output_dir)?;
    let main_name = relative_main
        .file_name()
        .context("Invalid LaTeX filename")?;
    let cwd = mirrored.join(relative_main.parent().context("Invalid LaTeX path")?);
    let stem = Path::new(main_name)
        .file_stem()
        .context("Invalid LaTeX filename")?;
    let output_path = |extension: &str| {
        let mut filename = stem.to_os_string();
        filename.push(".");
        filename.push(extension);
        output_dir.join(filename)
    };
    let mut recent_lines = VecDeque::new();
    for pass in 0..3 {
        recent_lines.clear();
        let mut output_argument = OsString::from("-output-directory=");
        output_argument.push(&output_dir);
        let capture_path = output_dir.join("compiler-output.txt");
        let capture = fs::File::create(&capture_path)?;
        let mut child = new_command(input.engine.executable())
            .args([
                "-no-shell-escape",
                "-interaction=nonstopmode",
                "-halt-on-error",
                "-file-line-error",
                "-recorder",
            ])
            .arg(output_argument)
            .arg(Path::new(".").join(main_name))
            .current_dir(&cwd)
            .env("openout_any", "p")
            .stdin(Stdio::null())
            .stdout(capture.try_clone()?)
            .stderr(capture)
            .kill_on_drop(true)
            .spawn()
            .with_context(|| {
                format!(
                    "Unable to start {}. Install it with your TeX distribution.",
                    input.engine.executable()
                )
            })?;
        let status = child.status().await?;
        use std::io::{BufRead as _, Read as _, Seek as _, SeekFrom};
        let mut captured = fs::File::open(capture_path)?;
        let length = captured.metadata()?.len();
        captured.seek(SeekFrom::Start(length.saturating_sub(65536)))?;
        for line in std::io::BufReader::new(captured.take(65536)).split(b'\n') {
            let line = String::from_utf8_lossy(&line?).trim().to_owned();
            recent_lines.push_back(line);
        }
        if !status.success() {
            return Ok(Err(diagnostic(
                &recent_lines,
                &cwd,
                &mirrored,
                &input.directory,
            )));
        }
        let needs_rerun = recent_lines.iter().any(|line| {
            line.contains("Rerun")
                || line.contains("rerun to get")
                || (pass == 0 && line.contains("No file") && line.ends_with(".toc."))
        });
        if !needs_rerun {
            break;
        }
    }
    let path = output_path("pdf");
    let layout = DocumentLayout::new(poppler::sizes(&path).map_err(anyhow::Error::msg)?);
    let page_index = input.page.saturating_sub(1).min(layout.pages.len() - 1);
    let visible = if input.visible.is_empty() || input.visible.start >= layout.pages.len() {
        page_index..page_index + 1
    } else {
        input.visible.start..input.visible.end.min(layout.pages.len())
    };
    let mut pages = BTreeMap::new();
    for index in visible {
        let pixels = poppler::render(&path, index + 1).map_err(anyhow::Error::msg)?;
        let image = Image::from_bytes(ImageFormat::Png, pixels);
        let id = image.id();
        let update = if input.cached_images.get(&index) == Some(&id) {
            PageUpdate::Unchanged(id)
        } else {
            let image = image.to_image_data(renderer.clone())?;
            PageUpdate::Rendered(PageImage::Decoded { id, image })
        };
        pages.insert(index, update);
    }
    let dependencies = recorder_paths(&output_path("fls"), &cwd, &mirrored, &input.directory)?;
    Ok(Ok(Output {
        source: PdfSource {
            path,
            _owner: Some(temporary),
        },
        layout,
        dependencies,
        pages,
    }))
}

fn recorder_paths(
    path: &Path,
    cwd: &Path,
    mirrored: &Path,
    root: &Path,
) -> Result<BTreeSet<PathBuf>> {
    use std::io::{BufRead as _, BufReader};
    use std::os::unix::ffi::OsStrExt as _;
    let reader = BufReader::new(fs::File::open(path)?);
    let mut dependencies = BTreeSet::new();
    for line in reader.split(b'\n') {
        if let Some(path) = line?.strip_prefix(b"INPUT ")
            && let Some(path) =
                original_path(Path::new(OsStr::from_bytes(path)), cwd, mirrored, root)
        {
            dependencies.insert(path);
        }
    }
    Ok(dependencies)
}

pub(super) async fn run(
    input: Input,
    executor: BackgroundExecutor,
    renderer: SvgRenderer,
) -> std::result::Result<Output, Diagnostic> {
    select! {
        result = compile(input, renderer).fuse() => result.unwrap_or_else(|error| Err(Diagnostic {
            message: format!("{error:#}"),
            location: None,
        })),
        _ = executor.timer(Duration::from_secs(60)).fuse() => Err(Diagnostic {
            message: "LaTeX build timed out after 60 seconds.".to_owned(),
            location: None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compiles_unsaved_root_and_chapter_in_isolation() {
        use crate::pdf::text::TextLayer;

        if std::process::Command::new("pdflatex")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }

        let project = tempfile::tempdir().expect("temporary project");
        let root = project.path().join("main.tex");
        let chapter = project.path().join("chapters/introduction.tex");
        fs::create_dir(chapter.parent().expect("chapter directory")).expect("create chapters");
        fs::write(&root, "saved root").expect("saved root");
        fs::write(&chapter, "saved chapter").expect("saved chapter");
        let source = r"\documentclass{article}
\begin{document}
Draft title
\input{chapters/introduction}
\newpage
Second page
\end{document}";
        let input = |chapter_text: &str| Input {
            directory: project.path().to_owned(),
            main: root.clone(),
            overlays: BTreeMap::from([
                ("main.tex".into(), source.as_bytes().to_vec()),
                (
                    "chapters/introduction.tex".into(),
                    chapter_text.as_bytes().to_vec(),
                ),
            ]),
            engine: Engine::Pdf,
            page: 1,
            visible: 0..1,
            cached_images: BTreeMap::new(),
        };
        let renderer = SvgRenderer::new(Arc::new(()));

        let good = futures::executor::block_on(compile(input("Unsaved chapter"), renderer.clone()))
            .expect("build environment");
        let output = match good {
            Ok(output) => output,
            Err(error) => panic!("{}", error.message),
        };
        assert!(output.dependencies.contains(&chapter));
        assert_eq!(output.layout.pages.len(), 2);
        assert_eq!(output.pages.keys().copied().collect::<Vec<_>>(), [0]);
        let Some(PageUpdate::Rendered(image)) = output.pages.get(&0) else {
            panic!("visible page should be decoded before the PDF is shown");
        };
        let mut edited = input("Unsaved chapter % invisible comment");
        edited.cached_images.insert(0, image.id());
        let unchanged = futures::executor::block_on(compile(edited, renderer.clone()))
            .expect("build environment");
        let Ok(unchanged) = unchanged else {
            panic!("comment should compile")
        };
        assert!(
            matches!(unchanged.pages.get(&0), Some(PageUpdate::Unchanged(id)) if *id == image.id())
        );
        let text =
            TextLayer::load(output.source.path(), output.layout.pages.len()).expect("text layer");
        assert!(text.source.contains("Draft title"));
        assert!(text.source.contains("Unsaved chapter"));
        assert!(!project.path().join("main.pdf").exists());
        assert_eq!(
            fs::read_to_string(&chapter).expect("unchanged chapter"),
            "saved chapter"
        );
        let failed =
            futures::executor::block_on(compile(input(r"\undefinedcommand"), renderer.clone()))
                .expect("build environment");
        let Err(error) = failed else {
            panic!("invalid chapter should fail");
        };
        assert_eq!(error.location, Some((chapter, 1)));
        assert!(output.source.path().is_file());
    }
}
