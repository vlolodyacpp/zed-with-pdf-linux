pub(super) mod latex;
mod layout;
mod poppler;
mod position;
mod search;
mod text;

use gpui::{ClipboardItem, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, rgba, size};
use search::TextState;
use workspace::searchable::SearchableItemHandle;

use layout::{Axis, DocumentLayout};

use gpui::{
    Bounds, Entity, EventEmitter, FocusHandle, Focusable, Image, ImageFormat, ImageSource,
    ObjectFit, Point, Render, RenderImage, ScrollEvent, Task, canvas, img, point,
};
use project::{Project, ProjectEntryId, ProjectPath};
use std::{cell::Cell, collections::BTreeMap, ops::Range, path::PathBuf, rc::Rc, sync::Arc};
use ui::{ScrollAxes, ScrollableHandle, Scrollbars, WithScrollbar, prelude::*};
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

#[derive(Clone, Default)]
struct PdfScroll {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    offset: Rc<Cell<Point<Pixels>>>,
    limit: Rc<Cell<Point<Pixels>>>,
}

impl ScrollableHandle for PdfScroll {
    fn viewport(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }
    fn offset(&self) -> Point<Pixels> {
        self.offset.get()
    }
    fn max_offset(&self) -> Point<Pixels> {
        self.limit.get()
    }
    fn set_offset(&self, position: Point<Pixels>) {
        let max = self.max_offset();
        self.offset.set(point(
            position.x.clamp(-max.x, px(0.)),
            position.y.clamp(-max.y, px(0.)),
        ));
    }
}

#[derive(Clone)]
struct PdfSource {
    path: PathBuf,
    _owner: Option<Arc<tempfile::TempDir>>,
}

impl PdfSource {
    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

enum PageImage {
    Asset(Arc<Image>),
    Decoded { id: u64, image: Arc<RenderImage> },
}

impl PageImage {
    fn id(&self) -> u64 {
        match self {
            Self::Asset(image) => image.id(),
            Self::Decoded { id, .. } => *id,
        }
    }

    fn source(&self) -> ImageSource {
        match self {
            Self::Asset(image) => ImageSource::Image(image.clone()),
            Self::Decoded { image, .. } => ImageSource::Render(image.clone()),
        }
    }

    fn release(self, cx: &mut App) {
        match self {
            Self::Asset(image) => image.release_asset(cx),
            Self::Decoded { image, .. } => cx.drop_image(image, None),
        }
    }
}

pub(super) struct PdfView {
    latex: Option<latex::Preview>,
    document: Entity<Document>,
    focus: FocusHandle,
    page: usize,
    zoom: f32,
    scroll: PdfScroll,
    horizontal: Axis,
    vertical: Axis,
    layout: DocumentLayout,
    restored_center: Option<f32>,
    text: TextState,
    images: BTreeMap<usize, Result<PageImage, String>>,
    visible_pages: Range<usize>,
    error: Option<String>,
    loading: Option<Task<()>>,
}

impl PdfView {
    fn open(document: Entity<Document>, cx: &mut Context<Self>) -> Self {
        let page = position::load(&document.read(cx).absolute, cx);
        Self::new(document, page, 1., cx)
    }

    fn new(document: Entity<Document>, page: usize, zoom: f32, cx: &mut Context<Self>) -> Self {
        let mut view = Self::empty(document, page, zoom, cx);
        view.reload(cx);
        view
    }

    fn empty(document: Entity<Document>, page: usize, zoom: f32, cx: &mut Context<Self>) -> Self {
        cx.on_release(|view, cx| view.retain_pages(0..0, cx))
            .detach();
        Self {
            latex: None,
            document,
            focus: cx.focus_handle(),
            page,
            zoom,
            scroll: PdfScroll::default(),
            horizontal: Axis::default(),
            vertical: Axis::default(),
            layout: DocumentLayout::default(),
            restored_center: None,
            text: TextState::default(),
            images: BTreeMap::new(),
            visible_pages: 0..0,
            error: None,
            loading: None,
        }
    }

    fn source(&self, cx: &App) -> Option<PdfSource> {
        match &self.latex {
            Some(preview) => preview.source.clone(),
            None => Some(PdfSource {
                path: self.document.read(cx).absolute.clone(),
                _owner: None,
            }),
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.retain_pages(0..0, cx);
        self.layout = DocumentLayout::default();
        self.text = TextState::default();
        cx.emit(workspace::searchable::SearchEvent::MatchesInvalidated);
        self.error = None;
        self.vertical = Axis::default();
        self.scroll.limit.set(Point::default());
        self.scroll.set_offset(Point::default());
        let path = self.document.read(cx).absolute.clone();
        let task =
            cx.background_spawn(async move { poppler::sizes(&path).map(DocumentLayout::new) });
        self.loading = Some(cx.spawn(async move |view, cx| {
            let result = task.await;
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| {
                    view.loading = None;
                    match result {
                        Ok(layout) => {
                            view.layout = layout;
                            view.load_text(cx);
                        }
                        Err(error) => view.error = Some(error),
                    }
                    cx.notify();
                });
            }
        }));
        cx.notify();
    }

    fn retain_pages(&mut self, range: Range<usize>, cx: &mut App) {
        let outside: Vec<_> = self
            .images
            .keys()
            .copied()
            .filter(|index| !range.contains(index))
            .collect();
        for index in outside {
            if let Some(Ok(image)) = self.images.remove(&index) {
                image.release(cx);
            }
        }
    }

    fn request_pages(&mut self, visible: Range<usize>, cx: &mut Context<Self>) {
        let nearby =
            visible.start.saturating_sub(1)..(visible.end + 1).min(self.layout.pages.len());
        self.retain_pages(nearby.clone(), cx);
        let prefetch = if self.latex.is_some() { 0..0 } else { nearby };
        if self.loading.is_some() {
            return;
        }
        let Some(index) = visible
            .chain(prefetch)
            .find(|index| !self.images.contains_key(index))
        else {
            return;
        };
        let Some(source) = self.source(cx) else {
            return;
        };
        let task = cx.background_spawn(async move { poppler::render(source.path(), index + 1) });
        self.loading = Some(cx.spawn(async move |view, cx| {
            let result = task.await;
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| {
                    view.loading = None;
                    let image = result.map(|png| {
                        let image = Arc::new(Image::from_bytes(ImageFormat::Png, png));
                        image.claim_asset(cx);
                        PageImage::Asset(image)
                    });
                    view.images.insert(index, image);
                    cx.notify();
                });
            }
        }));
    }

    fn update_layout(&mut self) -> std::ops::Range<usize> {
        let size = self.scroll.viewport().size;
        let w = f32::from(size.width);
        let h = f32::from(size.height);
        let pages = &self.layout.pages;
        let (Some(first), Some(last)) = (pages.first(), pages.last()) else {
            return 0..0;
        };
        if w <= 0. || h <= 0. {
            return 0..0;
        }
        let scale = ((w - 24.).max(1.) / self.layout.width).min((h - 24.).max(1.) / first.height)
            * self.zoom;
        let offset = self.scroll.offset();
        let (x, y) = if self.vertical.scale > 0. {
            (
                self.horizontal.center(offset.x.into()),
                self.restored_center
                    .take()
                    .unwrap_or_else(|| self.vertical.center(offset.y.into())),
            )
        } else {
            (
                self.layout.width / 2.,
                pages
                    .get(self.page.saturating_sub(1))
                    .unwrap_or(last)
                    .middle(),
            )
        };
        self.horizontal = Axis::new(
            self.layout.width,
            self.layout.width,
            self.layout.width,
            w,
            scale,
        );
        self.vertical = Axis::new(last.top + last.height, first.height, last.height, h, scale);
        self.scroll
            .limit
            .set(point(px(self.horizontal.extent), px(self.vertical.extent)));
        self.scroll.set_offset(point(
            px(self.horizontal.offset(x)),
            px(self.vertical.offset(y)),
        ));
        let top = (-f32::from(self.scroll.offset().y) - self.vertical.padding) / scale;
        self.page = self.layout.page_at(top + h / (2. * scale)) + 1;
        self.layout.visible(top, h / scale)
    }

    fn go_to(&mut self, number: usize, cx: &mut Context<Self>) {
        if self.vertical.scale == 0. {
            return;
        }
        if let Some(page) = self.layout.pages.get(number.saturating_sub(1)) {
            let target = page.top
                + (page.height / 2.)
                    .min((self.vertical.viewport / 2. - 10.).max(0.) / self.vertical.scale);
            self.scroll.set_offset(point(
                self.scroll.offset().x,
                px(self.vertical.offset(target)),
            ));
            cx.notify();
        }
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.zoom = zoom.clamp(0.25, 6.);
        cx.notify();
    }

    fn text_hit(&self, position: Point<Pixels>, clicks: usize) -> Option<std::ops::Range<usize>> {
        let scale = self.vertical.scale;
        if scale <= 0. {
            return None;
        }
        let local = position - self.scroll.viewport().origin - self.scroll.offset();
        let y = (f32::from(local.y) - self.vertical.padding) / scale;
        let index = self.layout.page_at(y);
        let page = self.layout.pages.get(index)?;
        let x = (f32::from(local.x) - self.horizontal.padding) / scale
            - (self.layout.width - page.width) / 2.;
        self.text.layer.hit(index, x, y - page.top, clicks)
    }

    fn begin_selection(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.text.anchor = self.text_hit(event.position, event.click_count);
        self.text.selection = self.text.anchor.clone().unwrap_or_default();
        cx.notify();
    }

    fn extend_selection(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.text.anchor = None;
            return;
        }
        let Some(anchor) = &self.text.anchor else {
            return;
        };
        let Some(hit) = self.text_hit(event.position, 1) else {
            return;
        };
        let range = anchor.start.min(hit.start)..anchor.end.max(hit.end);
        if range != self.text.selection {
            self.text.selection = range;
            cx.notify();
        }
    }

    fn end_selection(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.text.anchor = None;
    }

    fn copy_text(&self, cx: &mut App) {
        let selected = self.text.selected();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut delta = event.delta.pixel_delta(px(48.));
        if event.modifiers.control {
            let steps = (f32::from(delta.y) / 48.).clamp(-4., 4.);
            self.set_zoom(self.zoom * 1.15_f32.powf(steps), cx);
        } else {
            if event.modifiers.shift && delta.x == px(0.) {
                delta = point(delta.y, px(0.));
            }
            self.scroll.set_offset(self.scroll.offset() + delta);
            cx.notify();
        }
        cx.stop_propagation();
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
        let path = &self.document.read(cx).absolute;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if self.latex.is_some() {
            format!("{name} Preview").into()
        } else {
            name.into_owned().into()
        }
    }
    fn tab_tooltip_text(&self, cx: &App) -> Option<SharedString> {
        Some(self.document.read(cx).absolute.display().to_string().into())
    }
    fn for_each_project_item(
        &self,
        cx: &App,
        callback: &mut dyn FnMut(gpui::EntityId, &dyn project::ProjectItem),
    ) {
        if self.latex.is_none() {
            callback(self.document.entity_id(), self.document.read(cx));
        }
    }
    fn as_searchable(
        &self,
        handle: &Entity<Self>,
        _: &App,
    ) -> Option<Box<dyn SearchableItemHandle>> {
        Some(Box::new(handle.clone()))
    }
    fn can_split(&self) -> bool {
        self.latex.is_none()
    }
    fn clone_on_split(
        &self,
        _: Option<WorkspaceId>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<Entity<Self>>> {
        Task::ready(
            self.latex
                .is_none()
                .then(|| cx.new(|cx| Self::new(self.document.clone(), self.page, self.zoom, cx))),
        )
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
        Self::open(item, cx)
    }
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let previous_page = self.page;
        let visible = self.update_layout();
        self.visible_pages = visible.clone();
        if self.latex.is_none() && self.page != previous_page {
            let path = self.document.read(cx).absolute.clone();
            position::remember(&path, self.page, cx);
        }
        if !visible.is_empty() {
            self.request_pages(visible.clone(), cx);
        }
        let count = self.layout.pages.len();
        let toolbar = h_flex()
            .flex_none()
            .gap_1()
            .p_1()
            .flex_wrap()
            .child(Button::new("prev", "‹").disabled(self.page <= 1).on_click(
                cx.listener(|view, _, _, cx| view.go_to(view.page.saturating_sub(1), cx)),
            ))
            .child(Label::new(if count == 0 {
                "PDF".to_owned()
            } else {
                format!("{} / {count}", self.page)
            }))
            .child(
                Button::new("next", "›")
                    .disabled(self.page >= count)
                    .on_click(cx.listener(|view, _, _, cx| view.go_to(view.page + 1, cx))),
            )
            .child(
                Button::new("out", "−")
                    .disabled(self.zoom <= 0.25)
                    .on_click(cx.listener(|view, _, _, cx| view.set_zoom(view.zoom / 1.15, cx))),
            )
            .child(
                Button::new("fit", format!("{:.0}%", self.zoom * 100.))
                    .on_click(cx.listener(|view, _, _, cx| view.set_zoom(1., cx))),
            )
            .child(
                Button::new("in", "+")
                    .disabled(self.zoom >= 6.)
                    .on_click(cx.listener(|view, _, _, cx| view.set_zoom(view.zoom * 1.15, cx))),
            )
            .child(
                Button::new(
                    "reload",
                    if self.latex.is_some() {
                        "Build"
                    } else {
                        "Reload"
                    },
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    if view.latex.is_some() {
                        view.queue_latex(true, cx);
                    } else {
                        view.reload(cx);
                    }
                })),
            );
        let toolbar = if count == 0 {
            toolbar
        } else if self.text.loading.is_some() {
            toolbar.child(Label::new("Reading text…"))
        } else if let Some(error) = &self.text.error {
            toolbar.child(Label::new(error.clone()))
        } else if self.text.layer.source.is_empty() {
            toolbar.child(Label::new("No text layer"))
        } else {
            toolbar
                .child(Button::new("find-pdf", "Find").on_click(cx.listener(
                    |view, _, window, cx| {
                        view.focus.focus(window, cx);
                        match cx.build_action("buffer_search::Deploy", None) {
                            Ok(action) => window.dispatch_action(action, cx),
                            Err(error) => log::error!("Unable to open PDF search: {error}"),
                        }
                    },
                )))
                .child(
                    Button::new("copy-pdf", "Copy")
                        .disabled(self.text.selection.is_empty())
                        .on_click(cx.listener(|view, _, _, cx| view.copy_text(cx))),
                )
        };
        let bounds = self.scroll.bounds.clone();
        let id = cx.entity_id();
        let mut content = div()
            .id("pdf-document")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .on_scroll(cx.listener(Self::wheel))
            .on_mouse_move(cx.listener(Self::extend_selection))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_selection))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_selection))
            .child(
                canvas(
                    move |rect, _, cx| {
                        if bounds.replace(rect) != rect {
                            cx.notify(id);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        if count == 0 {
            content = content.child(Label::new(self.error.clone().unwrap_or_else(|| {
                if self.latex.is_some() {
                    String::new()
                } else {
                    "Loading PDF…".into()
                }
            })));
        }
        let offset = self.scroll.offset();
        for index in visible {
            let Some(page) = self.layout.pages.get(index) else {
                continue;
            };
            let scale = self.vertical.scale;
            let left = self.horizontal.padding + (self.layout.width - page.width) * scale / 2.;
            let top = self.vertical.padding + page.top * scale;
            let highlights = self.text.highlights(index);
            let sheet = div()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::begin_selection))
                .when(self.text.layer.page_range(index).is_some(), |sheet| {
                    sheet.cursor_text()
                })
                .absolute()
                .left(offset.x + px(left))
                .top(offset.y + px(top))
                .w(px(page.width * scale))
                .h(px(page.height * scale))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .bg(cx.theme().colors().elevated_surface_background);
            content = content.child(match self.images.get(&index) {
                Some(Ok(image)) => sheet
                    .child(
                        img(image.source())
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    )
                    .when(!highlights.is_empty(), |sheet| {
                        sheet.child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, _| {
                                    for (rect, color) in highlights {
                                        let origin = bounds.origin
                                            + point(px(rect.left * scale), px(rect.top * scale));
                                        window.paint_quad(gpui::fill(
                                            Bounds::new(
                                                origin,
                                                size(
                                                    px(rect.width * scale),
                                                    px(rect.height * scale),
                                                ),
                                            ),
                                            rgba(color),
                                        ));
                                    }
                                },
                            )
                            .absolute()
                            .left_0()
                            .top_0()
                            .size_full(),
                        )
                    }),
                Some(Err(error)) => sheet.child(Label::new(error.clone())),
                None => sheet.child(Label::new(format!("Loading page {}…", index + 1))),
            });
        }
        let content = content.custom_scrollbars(
            Scrollbars::always_visible(ScrollAxes::Both)
                .id("pdf-scrollbars")
                .with_track_along(ScrollAxes::Both, cx.theme().colors().surface_background)
                .tracked_scroll_handle(&self.scroll)
                .tracked_entity(id),
            window,
            cx,
        );
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .key_context("PdfView")
            .on_action(cx.listener(|view, _: &editor::actions::Copy, _, cx| view.copy_text(cx)))
            .on_action(cx.listener(|view, _: &editor::actions::SelectAll, _, cx| {
                view.text.selection = 0..view.text.layer.source.len();
                cx.notify();
            }))
            .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.modified() || count == 0 {
                    return;
                }
                let page = match event.keystroke.key.as_str() {
                    "escape" if !view.text.selection.is_empty() => {
                        view.text.selection = 0..0;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    "pageup" if view.page > 1 => view.page - 1,
                    "pagedown" if view.page < count => view.page + 1,
                    "home" => 1,
                    "end" => count,
                    _ => return,
                };
                cx.stop_propagation();
                view.go_to(page, cx);
            }))
            .children(self.latex_controls(cx))
            .child(toolbar)
            .child(content)
    }
}
