mod build;

use super::{Document, DocumentLayout, PdfSource, PdfView, poppler};
use build::{Diagnostic, Engine, Input, Output, PageUpdate};
use editor::Editor;
use gpui::{
    App, Context, Entity, Focusable, PathPromptOptions, Subscription, Task, WeakEntity, Window,
    actions,
};
use language::{Buffer, BufferEvent};
use project::{
    Project, ProjectPath, buffer_store::BufferStoreEvent, trusted_worktrees::TrustedWorktrees,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};
use ui::{ScrollableHandle, prelude::*};
use util::ResultExt as _;
use workspace::{Pane, Toast, Workspace, notifications::NotificationId};

actions!(
    latex,
    [
        /// Open a live PDF preview of the current LaTeX document to the right.
        OpenPreviewToTheSide,
        /// Choose the main LaTeX source file to preview.
        ChooseMainFile,
    ]
);

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &OpenPreviewToTheSide, window, cx| {
            open(workspace, false, window, cx)
        });
        workspace.register_action(|workspace, _: &ChooseMainFile, window, cx| {
            open(workspace, true, window, cx)
        });
    })
    .detach();
}

fn message(workspace: &mut Workspace, message: impl Into<String>, cx: &mut Context<Workspace>) {
    workspace.show_toast(
        Toast::new(
            NotificationId::unique::<OpenPreviewToTheSide>(),
            message.into(),
        ),
        cx,
    );
}

fn is_tex(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tex") || ext.eq_ignore_ascii_case("latex"))
}

fn is_source(path: &Path) -> bool {
    is_tex(path)
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ["sty", "cls", "bib", "bbl", "tikz", "pgf", "def", "cfg"]
                    .iter()
                    .any(|suffix| ext.eq_ignore_ascii_case(suffix))
            })
}

fn document_root(source: &Path, text: &str, boundary: &Path) -> Option<PathBuf> {
    let directory = source.parent()?;
    let directive = text.lines().take(32).find_map(|line| {
        let (key, value) = line.trim().strip_prefix('%')?.trim().split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("!tex root")
            .then_some(value.trim().trim_matches('"'))
    });
    if let Some(directive) = directive {
        let root = directory.join(directive);
        let root = root.canonicalize().ok()?;
        return (root.starts_with(boundary) && root.is_file() && is_tex(&root)).then_some(root);
    }
    if text.lines().any(|line| {
        line.split('%')
            .next()
            .is_some_and(|code| code.contains("\\documentclass"))
    }) {
        return Some(source.to_owned());
    }
    directory
        .ancestors()
        .take_while(|parent| parent.starts_with(boundary))
        .map(|parent| parent.join("main.tex"))
        .find(|candidate| candidate != source && candidate.is_file())
        .or_else(|| Some(source.to_owned()))
}

pub fn is_latex_file(editor: &Entity<Editor>, cx: &App) -> bool {
    editor.read(cx).active_buffer(cx).is_some_and(|buffer| {
        buffer
            .read(cx)
            .file()
            .is_some_and(|file| file.is_local() && is_tex(&file.full_path(cx)))
    })
}

fn open(workspace: &mut Workspace, choose: bool, window: &mut Window, cx: &mut Context<Workspace>) {
    if !workspace.project().read(cx).is_local() {
        message(workspace, "LaTeX preview requires a local project.", cx);
        return;
    }
    let Some(item) = workspace.item_for_action(window, cx) else {
        return;
    };
    let editor = item.act_as::<Editor>(cx);
    let origin = workspace.pane_for_item_id(item.item_id());
    if choose {
        choose_file(
            editor.as_ref().map(Entity::downgrade),
            origin.as_ref().map(Entity::downgrade),
            window,
            cx,
        );
    } else if let (Some(editor), Some(origin)) = (editor, origin) {
        open_preview_to_the_side(workspace, editor, origin, window, cx);
    }
}

pub fn open_preview_to_the_side(
    workspace: &mut Workspace,
    editor: Entity<Editor>,
    origin: Entity<Pane>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let project = workspace.project().clone();
    let source = editor.read(cx).active_buffer(cx).and_then(|buffer| {
        let buffer = buffer.read(cx);
        let file = buffer.file()?;
        let absolute = file.file_system_abs_path(cx)?;
        let path = ProjectPath::from_file(file.as_ref(), cx);
        is_tex(&absolute).then(|| (path, absolute, buffer.snapshot().text()))
    });
    let Some((path, absolute, text)) = source else {
        message(
            workspace,
            "Open a .tex file from your project to start a LaTeX preview.",
            cx,
        );
        return;
    };
    let Some(boundary) = directory(&project, &path, cx) else {
        return;
    };
    let weak_editor = Some(editor.downgrade());
    let original_pane = Some(origin.downgrade());
    let root = cx.background_spawn(async move { document_root(&absolute, &text, &boundary) });
    cx.spawn_in(window, async move |workspace, cx| {
        let root = root.await;
        workspace
            .update_in(cx, |workspace, window, cx| {
                if let Some(root) = root {
                    show(workspace, root, weak_editor, original_pane, window, cx);
                } else {
                    choose_file(weak_editor, original_pane, window, cx);
                }
            })
            .log_err();
    })
    .detach();
}

fn choose_file(
    editor: Option<WeakEntity<Editor>>,
    origin: Option<WeakEntity<Pane>>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let selected = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Choose the main LaTeX file".into()),
    });
    cx.spawn_in(window, async move |workspace, cx| match selected.await {
        Ok(Ok(Some(paths))) => {
            if let Some(path) = paths.into_iter().next() {
                workspace
                    .update_in(cx, |workspace, window, cx| {
                        show(workspace, path, editor, origin, window, cx);
                    })
                    .log_err();
            }
        }
        Ok(Err(error)) => {
            workspace
                .update_in(cx, |workspace, _, cx| {
                    message(workspace, error.to_string(), cx)
                })
                .log_err();
        }
        _ => {}
    })
    .detach();
}

fn directory(project: &Entity<Project>, path: &ProjectPath, cx: &App) -> Option<PathBuf> {
    let project = project.read(cx);
    let worktree = project.worktree_for_id(path.worktree_id, cx)?.read(cx);
    let root = worktree.abs_path();
    if worktree.is_single_file() {
        Some(root.parent()?.to_owned())
    } else {
        Some(root.to_path_buf())
    }
}

fn trusted(project: &Entity<Project>, path: &ProjectPath, cx: &mut App) -> bool {
    project.read(cx).is_local()
        && TrustedWorktrees::try_get_global(cx).is_some_and(|trust| {
            let worktrees = project.read(cx).worktree_store();
            trust.update(cx, |trust, cx| {
                trust.can_trust(&worktrees, path.worktree_id, cx)
            })
        })
}

fn show(
    workspace: &mut Workspace,
    root: PathBuf,
    editor: Option<WeakEntity<Editor>>,
    origin: Option<WeakEntity<Pane>>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let project = workspace.project().clone();
    let Some(path) = project
        .read(cx)
        .find_project_path(&root, cx)
        .filter(|_| is_tex(&root))
    else {
        message(
            workspace,
            "Choose a .tex file inside the current project.",
            cx,
        );
        return;
    };
    let Some(directory) = directory(&project, &path, cx) else {
        return;
    };
    if !trusted(&project, &path, cx) {
        message(
            workspace,
            "Trust this local folder to enable LaTeX compilation.",
            cx,
        );
        return;
    }
    let existing = workspace.items_of_type::<PdfView>(cx).find(|view| {
        view.read(cx)
            .latex
            .as_ref()
            .is_some_and(|preview| preview.root == root)
    });
    if let Some(view) = existing {
        if let Some(pane) = workspace.pane_for_item_id(view.entity_id()) {
            pane.update(cx, |pane, cx| {
                if let Some(index) = pane.index_for_item(&view) {
                    pane.activate_item(index, false, false, window, cx);
                }
            });
        }
    } else {
        let origin = origin
            .and_then(|origin| origin.upgrade())
            .unwrap_or_else(|| workspace.active_pane().clone());
        let target = workspace.adjacent_pane_of(&origin, window, cx);
        let document = cx.new(|_| Document {
            path,
            absolute: root.clone(),
            entry: None,
        });
        let workspace_handle = cx.weak_entity();
        let view = cx.new(|cx| {
            let mut view = PdfView::empty(document, 1, 1., cx);
            view.latex = Some(Preview::new(root, directory, project, workspace_handle));
            view.watch_latex(cx);
            view.queue_latex(true, cx);
            view
        });
        target.update(cx, |pane, cx| {
            // Workspace actions such as Save still target the source pane.
            pane.add_item(Box::new(view), false, false, None, window, cx)
        });
    }
    if let Some(editor) = editor.and_then(|editor| editor.upgrade()) {
        editor.focus_handle(cx).focus(window, cx);
    }
}

pub(super) struct Preview {
    pub(super) root: PathBuf,
    directory: PathBuf,
    project: Entity<Project>,
    workspace: WeakEntity<Workspace>,
    pub(super) source: Option<PdfSource>,
    dependencies: BTreeSet<PathBuf>,
    live: bool,
    engine: Engine,
    generation: usize,
    ready: bool,
    error: Option<Diagnostic>,
    debounce: Option<Task<()>>,
    build: Option<Task<()>>,
    subscriptions: Vec<Subscription>,
    buffers: BTreeMap<gpui::EntityId, Subscription>,
}

impl Preview {
    fn new(
        root: PathBuf,
        directory: PathBuf,
        project: Entity<Project>,
        workspace: WeakEntity<Workspace>,
    ) -> Self {
        Self {
            root,
            directory,
            project,
            workspace,
            source: None,
            dependencies: BTreeSet::new(),
            live: true,
            engine: Engine::default(),
            generation: 0,
            ready: false,
            error: None,
            debounce: None,
            build: None,
            subscriptions: Vec::new(),
            buffers: BTreeMap::new(),
        }
    }

    fn depends_on(&self, path: &Path) -> bool {
        path == self.root
            || self.dependencies.contains(path)
            || ((self.source.is_none() || self.error.is_some() || self.build.is_some())
                && path.starts_with(&self.directory)
                && is_source(path))
    }
}

impl PdfView {
    fn watch_latex(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.latex else {
            return;
        };
        let project = preview.project.clone();
        let store = project.read(cx).buffer_store().clone();
        let subscription = cx.subscribe(
            &store,
            |view, _, event: &BufferStoreEvent, cx| match event {
                BufferStoreEvent::BufferAdded(buffer) => view.watch_latex_buffer(buffer, cx),
                BufferStoreEvent::BufferDropped(_) => {
                    if let Some(preview) = &mut view.latex {
                        let store = preview.project.read(cx).buffer_store();
                        let open: BTreeSet<_> = store
                            .read(cx)
                            .buffers()
                            .map(|buffer| buffer.entity_id())
                            .collect();
                        preview.buffers.retain(|id, _| open.contains(id));
                    }
                }
                _ => {}
            },
        );
        preview.subscriptions.push(subscription);
        preview.subscriptions.push(cx.subscribe(
            &project,
            |view, project, event: &project::Event, cx| {
                let Some(preview) = &view.latex else {
                    return;
                };
                if let project::Event::WorktreeUpdatedEntries(worktree_id, entries) = event
                    && entries.iter().any(|(path, _, change)| {
                        let project = project.read(cx);
                        let path = ProjectPath {
                            worktree_id: *worktree_id,
                            path: path.clone(),
                        };
                        // Open source buffers already report edits and reloads.
                        project.absolute_path(&path, cx).is_some_and(|absolute| {
                            preview.depends_on(&absolute)
                                && (!is_source(&absolute)
                                    || matches!(
                                        change,
                                        project::PathChange::Added | project::PathChange::Removed
                                    )
                                    || project.buffer_store().read(cx).get_by_path(&path).is_none())
                        })
                    })
                {
                    view.queue_latex(false, cx);
                }
            },
        ));
        let buffers: Vec<_> = store.read(cx).buffers().collect();
        for buffer in buffers {
            self.watch_latex_buffer(&buffer, cx);
        }
    }

    fn watch_latex_buffer(&mut self, buffer: &Entity<Buffer>, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.latex else {
            return;
        };
        preview
            .buffers
            .entry(buffer.entity_id())
            .or_insert_with(|| {
                cx.subscribe(buffer, |view, buffer, event: &BufferEvent, cx| {
                    if matches!(event, BufferEvent::Edited { .. } | BufferEvent::Reloaded)
                        && let Some(preview) = &view.latex
                        && let Some(path) = buffer
                            .read(cx)
                            .file()
                            .and_then(|file| file.file_system_abs_path(cx))
                        && preview.depends_on(&path)
                    {
                        view.queue_latex(false, cx);
                    }
                })
            });
    }

    pub(super) fn queue_latex(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.latex else {
            return;
        };
        if !immediate && !preview.live {
            return;
        }
        let notify = immediate || preview.debounce.is_none();
        preview.generation += 1;
        preview.ready = immediate;
        preview.debounce = None;
        if immediate {
            self.start_latex(cx);
        } else {
            preview.debounce = Some(cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                if let Some(view) = view.upgrade() {
                    view.update(cx, |view, cx| {
                        if let Some(preview) = &mut view.latex {
                            preview.debounce = None;
                            preview.ready = true;
                        }
                        view.start_latex(cx);
                    });
                }
            }));
        }
        if notify {
            cx.notify();
        }
    }

    fn start_latex(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.latex else {
            return;
        };
        if !preview.ready || preview.build.is_some() {
            return;
        }
        preview.ready = false;
        let project_path = self.document.read(cx).path.clone();
        if !trusted(&preview.project, &project_path, cx) {
            preview.error = Some(Diagnostic {
                message: "Trust this local folder to enable LaTeX compilation.".into(),
                location: None,
            });
            cx.notify();
            return;
        }
        let overlays: BTreeMap<_, _> = preview
            .project
            .read(cx)
            .buffer_store()
            .read(cx)
            .buffers()
            .filter_map(|buffer| {
                let buffer = buffer.read(cx);
                if !buffer.is_dirty() {
                    return None;
                }
                let path = buffer.file()?.file_system_abs_path(cx)?;
                let relative = path.strip_prefix(&preview.directory).ok()?;
                is_source(relative)
                    .then(|| (relative.to_owned(), buffer.snapshot().text().into_bytes()))
            })
            .collect();
        let input = Input {
            directory: preview.directory.clone(),
            main: preview.root.clone(),
            overlays,
            engine: preview.engine,
            page: self.page,
            visible: self.visible_pages.clone(),
            cached_images: self
                .images
                .iter()
                .filter_map(|(&index, image)| Some((index, image.as_ref().ok()?.id())))
                .collect(),
        };
        let generation = preview.generation;
        let executor = cx.background_executor().clone();
        let renderer = cx.svg_renderer();
        let job = cx.background_spawn(async move { build::run(input, executor, renderer).await });
        preview.build = Some(cx.spawn(async move |view, cx| {
            let result = job.await;
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| {
                    let Some(preview) = &mut view.latex else {
                        return;
                    };
                    preview.build = None;
                    match result {
                        Ok(output) => {
                            preview.dependencies = output.dependencies.clone();
                            if generation == preview.generation {
                                view.finish_latex(output, cx);
                            }
                        }
                        Err(error) if generation == preview.generation => {
                            preview.error = Some(error)
                        }
                        Err(_) => {}
                    }
                    view.start_latex(cx);
                    cx.notify();
                });
            }
        }));
        cx.notify();
    }

    fn finish_latex(&mut self, output: Output, cx: &mut Context<Self>) {
        if let Some(preview) = &mut self.latex {
            preview.error = None;
            preview.source = Some(output.source);
        }
        self.loading = None;
        let mut previous = std::mem::take(&mut self.images);
        for (index, page) in output.pages {
            match page {
                PageUpdate::Unchanged(id) => {
                    if previous
                        .get(&index)
                        .and_then(|image| image.as_ref().ok())
                        .is_some_and(|image| image.id() == id)
                        && let Some(image) = previous.remove(&index)
                    {
                        self.images.insert(index, image);
                    }
                }
                PageUpdate::Rendered(image) => {
                    self.images.insert(index, Ok(image));
                }
            }
        }
        for image in previous.into_values().flatten() {
            image.release(cx);
        }
        if self.vertical.scale > 0.
            && let Some(old_page) = self.layout.pages.get(self.page.saturating_sub(1))
            && let Some(new_page) = output.layout.pages.get(self.page.saturating_sub(1))
        {
            let center = self.vertical.center(self.scroll.offset().y.into());
            let fraction = ((center - old_page.top) / old_page.height).clamp(0., 1.);
            self.restored_center = Some(new_page.top + fraction * new_page.height);
        }
        self.layout = output.layout;
        self.text = Default::default();
        self.error = None;
        self.load_text(cx);
        cx.emit(workspace::searchable::SearchEvent::MatchesInvalidated);
    }

    pub(super) fn latex_controls(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let preview = self.latex.as_ref()?;
        let status = if preview.build.is_some() {
            "Compiling…"
        } else if preview.debounce.is_some() {
            "Waiting for edits…"
        } else if preview.error.is_some() {
            "Build failed"
        } else if preview.source.is_some() {
            "PDF ready"
        } else {
            "Waiting for PDF…"
        };
        Some(
            v_flex()
                .flex_none()
                .px_1()
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            Button::new(
                                "latex-live",
                                if preview.live { "Live on" } else { "Live off" },
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(preview) = &mut view.latex {
                                    preview.live = !preview.live;
                                    if preview.live {
                                        view.queue_latex(true, cx);
                                    } else {
                                        preview.debounce = None;
                                        preview.ready = false;
                                        cx.notify();
                                    }
                                }
                            })),
                        )
                        .children(Engine::ALL.map(|engine| {
                            Button::new(engine.executable(), engine.label())
                                .disabled(engine == preview.engine)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    if let Some(preview) = &mut view.latex {
                                        preview.engine = engine;
                                        view.queue_latex(true, cx);
                                    }
                                }))
                        }))
                        .child(
                            Button::new("latex-export", "Save PDF As…")
                                .disabled(preview.source.is_none())
                                .on_click(cx.listener(|view, _, _, cx| view.export_latex(cx))),
                        )
                        .child(Label::new(status)),
                )
                .when_some(preview.error.as_ref(), |panel, error| {
                    let message = error.message.chars().take(500).collect::<String>();
                    panel.child(Label::new(message).color(Color::Error)).when(
                        error.location.is_some(),
                        |panel| {
                            panel.child(
                                Button::new("latex-error-location", "Go to error").on_click(
                                    cx.listener(|view, _, window, cx| {
                                        view.open_latex_error(window, cx)
                                    }),
                                ),
                            )
                        },
                    )
                }),
        )
    }

    fn open_latex_error(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = &self.latex else {
            return;
        };
        let Some((path, line)) = preview
            .error
            .as_ref()
            .and_then(|error| error.location.clone())
        else {
            return;
        };
        let Some(workspace) = preview.workspace.upgrade() else {
            return;
        };
        let task = workspace.update(cx, |workspace, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        });
        cx.spawn_in(window, async move |_, cx| {
            let Some(item) = task.await.log_err() else {
                return;
            };
            cx.update(|window, cx| {
                if let Some(editor) = item.downcast::<Editor>() {
                    editor.update(cx, |editor, cx| {
                        let Some(buffer) = editor.active_buffer(cx) else {
                            return;
                        };
                        let offset = buffer
                            .read(cx)
                            .snapshot()
                            .text()
                            .split_inclusive('\n')
                            .take(line.saturating_sub(1) as usize)
                            .map(str::len)
                            .sum();
                        let point = editor::MultiBufferOffset(offset);
                        editor.change_selections(
                            editor::SelectionEffects::scroll(editor::scroll::Autoscroll::center()),
                            window,
                            cx,
                            |selections| selections.select_ranges([point..point]),
                        );
                    });
                }
            })
            .log_err();
        })
        .detach();
    }

    fn export_latex(&self, cx: &mut Context<Self>) {
        let Some(preview) = &self.latex else {
            return;
        };
        let Some(source) = preview.source.clone() else {
            return;
        };
        let Some(directory) = preview.root.parent() else {
            return;
        };
        let filename = preview.root.with_extension("pdf");
        let picker = cx.prompt_for_new_path(
            directory,
            filename.file_name().and_then(|name| name.to_str()),
        );
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let destination = match picker.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |view, cx| view.export_error(error.to_string(), cx));
                    }
                    return;
                }
            };
            let result = executor
                .spawn(async move {
                    let parent = destination
                        .parent()
                        .ok_or_else(|| anyhow::anyhow!("Invalid export path"))?;
                    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
                    std::io::copy(&mut std::fs::File::open(source.path())?, &mut temp)?;
                    temp.persist(destination)?;
                    anyhow::Ok(())
                })
                .await;
            if let Err(error) = result
                && let Some(view) = view.upgrade()
            {
                view.update(cx, |view, cx| view.export_error(error.to_string(), cx));
            }
        })
        .detach();
    }

    fn export_error(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(workspace) = self
            .latex
            .as_ref()
            .and_then(|preview| preview.workspace.upgrade())
        {
            workspace.update(cx, |workspace, cx| {
                message(workspace, format!("Could not save PDF. {error}"), cx)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::UpdateGlobal as _;

    #[test]
    fn resolves_root_directive_and_nearest_main() {
        let project = tempfile::tempdir().expect("temporary project");
        let root = project.path().join("main.tex");
        let alternative = project.path().join("appendix.tex");
        let chapter = project.path().join("chapters/introduction.tex");
        std::fs::create_dir(chapter.parent().expect("chapter parent")).expect("create chapters");
        std::fs::write(&root, "").expect("write main");
        std::fs::write(&alternative, "").expect("write alternative root");
        assert_eq!(
            document_root(&chapter, "Chapter", project.path()),
            Some(root)
        );
        assert_eq!(
            document_root(&chapter, "% !TeX root = ../appendix.tex", project.path()),
            Some(alternative)
        );
        assert_eq!(
            document_root(&chapter, r"\documentclass{article}", project.path()),
            Some(chapter.clone())
        );
        assert_eq!(
            document_root(&chapter, "% !TeX root = ./missing.tex", project.path()),
            None
        );
    }

    #[gpui::test]
    async fn preview_action_reuses_the_right_pane_and_preserves_saving(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            cx.bind_keys([gpui::KeyBinding::new(
                "ctrl-s",
                workspace::Save { save_intent: None },
                None,
            )]);
            cx.set_global(db::AppDatabase::test_new());
            workspace::AppState::test(cx);
            editor::init(cx);
            init(cx);
            project::trusted_worktrees::init(Default::default(), cx);
            settings::SettingsStore::update_global(cx, |store, cx| {
                store
                    .set_user_settings(r#"{"session":{"trust_all_worktrees":true}}"#, cx)
                    .expect("valid trust settings");
            });
        });
        let fs = fs::FakeFs::new(cx.executor());
        let root = Path::new("/latex-preview-test");
        fs::Fs::create_dir(&*fs, root)
            .await
            .expect("create project");
        fs.insert_file(
            root.join("main.tex"),
            concat!(
                r"\documentclass{article}\begin{document}Test\end{document}",
                "\n"
            )
            .as_bytes()
            .to_vec(),
        )
        .await;
        let project = Project::test(fs.clone(), [root], cx).await;
        let (multi_workspace, window_cx) = cx.add_window_view(|window, cx| {
            workspace::MultiWorkspace::test_new(project.clone(), window, cx)
        });
        let workspace = window_cx.update(|_, cx| multi_workspace.read(cx).workspace().clone());
        let task = window_cx.update(|window, cx| {
            let path = project
                .read(cx)
                .find_project_path(root.join("main.tex"), cx)
                .expect("main file in test project");
            workspace.update(cx, |workspace, cx| {
                workspace.open_path(path, None, true, window, cx)
            })
        });
        let item = task.await.expect("open main source");
        let editor = item.downcast::<Editor>().expect("source editor");
        let open_preview = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                window.dispatch_action(Box::new(OpenPreviewToTheSide), cx);
            });
            cx.run_until_parked();
        };
        open_preview(window_cx);
        let edited_text = window_cx.update(|_, cx| {
            let buffer = editor.read(cx).active_buffer(cx).expect("source buffer");
            buffer.update(cx, |buffer, cx| {
                buffer
                    .edit([(0..0, "% Unsaved edit\n")], None, cx)
                    .expect("edit the source");
                buffer.snapshot().text()
            })
        });
        assert!(window_cx.update(|_, cx| item.is_dirty(cx)));
        window_cx.simulate_keystrokes("ctrl-s");
        assert!(
            !window_cx.update(|_, cx| item.is_dirty(cx)),
            "Ctrl+S should clean the source tab immediately after opening the preview"
        );
        assert_eq!(
            fs::Fs::load(&*fs, &root.join("main.tex"))
                .await
                .expect("read saved source"),
            edited_text
        );

        open_preview(window_cx);
        window_cx.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.panes().len(), 2);
            assert_eq!(workspace.items_of_type::<PdfView>(cx).count(), 1);
            assert!(editor.focus_handle(cx).is_focused(window));
            assert!(
                workspace.panes()[1]
                    .read(cx)
                    .active_item()
                    .expect("right pane preview")
                    .downcast::<PdfView>()
                    .is_some()
            );
        });
    }

    #[test]
    fn starts_with_an_empty_standalone_file() {
        let project = tempfile::tempdir().expect("temporary project");
        let source = project.path().join("draft.tex");
        assert_eq!(
            document_root(&source, "", project.path()),
            Some(source.clone())
        );
    }
}
