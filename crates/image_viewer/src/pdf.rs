mod poppler;

use gpui::{
    Entity, EventEmitter, FocusHandle, Focusable, Image, ImageFormat, ObjectFit, Render, Task, img,
};
use project::{Project, ProjectEntryId, ProjectPath};
use std::{path::PathBuf, sync::Arc};
use ui::prelude::*;
use workspace::{
    Pane, WorkspaceId,
    item::{Item, ProjectItem},
};

pub(super) struct Document {
    path: ProjectPath,
    absolute: PathBuf,
    entry: Option<ProjectEntryId>,
}

impl project::ProjectItem for Document {
    fn try_open(
        project: &Entity<Project>,
        path: &ProjectPath,
        cx: &mut App,
    ) -> Option<Task<anyhow::Result<Entity<Self>>>> {
        let project = project.read(cx);
        if !project.is_local() {
            return None;
        }
        let absolute = project.absolute_path(path, cx)?;
        if !absolute.extension()?.eq_ignore_ascii_case("pdf") {
            return None;
        }
        let entry = project.entry_for_path(path, cx).map(|entry| entry.id);
        let path = path.clone();
        Some(Task::ready(Ok(cx.new(|_| Self {
            path,
            absolute,
            entry,
        }))))
    }

    fn entry_id(&self, _: &App) -> Option<ProjectEntryId> {
        self.entry
    }
    fn project_path(&self, _: &App) -> Option<ProjectPath> {
        Some(self.path.clone())
    }
    fn is_dirty(&self) -> bool {
        false
    }
}

pub(super) struct PdfView {
    document: Entity<Document>,
    focus: FocusHandle,
    page: u32,
    count: Option<u32>,
    zoom: Option<u32>,
    image: Option<Arc<Image>>,
    dimensions: (u32, u32),
    error: Option<String>,
    loading: Option<Task<()>>,
}

impl PdfView {
    fn new(
        document: Entity<Document>,
        page: u32,
        zoom: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|view, cx| view.clear_image(cx)).detach();
        let mut view = Self {
            document,
            focus: cx.focus_handle(),
            page,
            count: None,
            zoom,
            image: None,
            dimensions: (0, 0),
            error: None,
            loading: None,
        };
        view.load(page, cx);
        view
    }

    fn clear_image(&mut self, cx: &mut App) {
        if let Some(image) = self.image.take() {
            image.release_asset(cx);
        }
    }

    fn load(&mut self, page: u32, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            return;
        }
        let path = self.document.read(cx).absolute.clone();
        let count = self.count;
        self.error = None;
        self.clear_image(cx);
        let task = cx.background_spawn(async move { poppler::render(&path, page, count) });
        self.loading = Some(cx.spawn(async move |view, cx| {
            let result = task.await;
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| {
                    view.loading = None;
                    match result {
                        Ok(page) => {
                            view.page = page.number;
                            view.count = Some(page.count);
                            view.dimensions = (page.width, page.height);
                            let image = Arc::new(Image::from_bytes(ImageFormat::Png, page.png));
                            image.claim_asset(cx);
                            view.image = Some(image);
                        }
                        Err(error) => view.error = Some(error),
                    }
                    cx.notify();
                });
            }
        }));
        cx.notify();
    }
}

impl EventEmitter<()> for PdfView {}
impl Focusable for PdfView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Item for PdfView {
    type Event = ();
    fn tab_content_text(&self, _: usize, cx: &App) -> SharedString {
        self.document
            .read(cx)
            .absolute
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
            .into()
    }
    fn tab_tooltip_text(&self, cx: &App) -> Option<SharedString> {
        Some(self.document.read(cx).absolute.display().to_string().into())
    }
    fn for_each_project_item(
        &self,
        cx: &App,
        callback: &mut dyn FnMut(gpui::EntityId, &dyn project::ProjectItem),
    ) {
        callback(self.document.entity_id(), self.document.read(cx));
    }
    fn can_split(&self) -> bool {
        true
    }
    fn clone_on_split(
        &self,
        _: Option<WorkspaceId>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<Entity<Self>>> {
        Task::ready(Some(cx.new(|cx| {
            Self::new(self.document.clone(), self.page, self.zoom, cx)
        })))
    }
}

impl ProjectItem for PdfView {
    type Item = Document;
    fn for_project_item(
        _: Entity<Project>,
        _: Option<&Pane>,
        item: Entity<Document>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(item, 1, None, cx)
    }
}

impl Render for PdfView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.loading.is_some();
        let pages = self.count.map_or_else(
            || "PDF".to_owned(),
            |count| format!("{} / {count}", self.page),
        );
        let toolbar = h_flex()
            .flex_none()
            .gap_1()
            .p_1()
            .flex_wrap()
            .child(
                Button::new("prev", "‹")
                    .disabled(busy || self.page <= 1)
                    .on_click(
                        cx.listener(|view, _, _, cx| view.load(view.page.saturating_sub(1), cx)),
                    ),
            )
            .child(Label::new(pages))
            .child(
                Button::new("next", "›")
                    .disabled(busy || self.page >= self.count.unwrap_or(1))
                    .on_click(
                        cx.listener(|view, _, _, cx| view.load(view.page.saturating_add(1), cx)),
                    ),
            )
            .child(
                Button::new("out", "−")
                    .disabled(self.zoom == Some(25))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.zoom = Some((view.zoom.unwrap_or(100) - 25).max(25));
                        cx.notify();
                    })),
            )
            .child(
                Button::new(
                    "fit",
                    self.zoom
                        .map_or_else(|| "Fit".to_owned(), |zoom| format!("{zoom}%")),
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.zoom = None;
                    cx.notify();
                })),
            )
            .child(
                Button::new("in", "+")
                    .disabled(self.zoom == Some(300))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.zoom = Some((view.zoom.unwrap_or(100) + 25).min(300));
                        cx.notify();
                    })),
            )
            .child(
                Button::new("reload", "Reload")
                    .disabled(busy)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.count = None;
                        view.load(view.page, cx);
                    })),
            );
        let content = if let Some(image) = &self.image {
            let image = img(image.clone())
                .object_fit(ObjectFit::Contain)
                .flex_none();
            if let Some(zoom) = self.zoom {
                let scale = zoom as f32 / 200.;
                div()
                    .id(("pdf-page", self.page as usize))
                    .size_full()
                    .overflow_scroll()
                    .child(
                        image
                            .w(px(self.dimensions.0 as f32 * scale))
                            .h(px(self.dimensions.1 as f32 * scale)),
                    )
                    .into_any_element()
            } else {
                image.size_full().into_any_element()
            }
        } else {
            Label::new(
                self.error
                    .clone()
                    .unwrap_or_else(|| "Loading PDF…".to_owned()),
            )
            .into_any_element()
        };
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let Some(count) = view.count else {
                    return;
                };
                let page = match event.keystroke.key.as_str() {
                    "pageup" if view.page > 1 => view.page - 1,
                    "pagedown" if view.page < count => view.page + 1,
                    "home" => 1,
                    "end" => count,
                    _ => return,
                };
                cx.stop_propagation();
                if page != view.page {
                    view.load(page, cx);
                }
            }))
            .child(toolbar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(content),
            )
    }
}
