use super::{
    PdfView,
    text::{Rect, TextLayer},
};
use gpui::{App, AppContext as _, Context, EventEmitter, Task, Window};
use project::search::SearchQuery;
use settings::{SeedQuerySetting, Settings as _};
use std::{ops::Range, sync::Arc};
use ui::ScrollableHandle;
use workspace::searchable::{Direction, SearchEvent, SearchOptions, SearchToken, SearchableItem};

#[derive(Default)]
pub(super) struct TextState {
    pub layer: Arc<TextLayer>,
    pub loading: Option<Task<()>>,
    pub error: Option<String>,
    pub selection: Range<usize>,
    pub anchor: Option<Range<usize>>,
    matches: Vec<Range<usize>>,
    active: Option<usize>,
}

impl TextState {
    pub fn selected(&self) -> &str {
        self.layer
            .source
            .get(self.selection.clone())
            .unwrap_or_default()
    }

    pub fn highlights(&self, page: usize) -> Vec<(Rect, u32)> {
        let mut highlights = Vec::new();
        let Some(page_range) = self.layer.page_range(page) else {
            return highlights;
        };
        let mut add = |range: &Range<usize>, color| {
            let clipped = range.start.max(page_range.start)..range.end.min(page_range.end);
            if !clipped.is_empty() {
                highlights.extend(self.layer.boxes(clipped).map(|(_, rect)| (rect, color)));
            }
        };
        // SearchQuery returns sorted, non-overlapping ranges. Only visit hits touching this page.
        let start = self
            .matches
            .partition_point(|range| range.end <= page_range.start);
        for (index, range) in self
            .matches
            .iter()
            .enumerate()
            .skip(start)
            .take_while(|(_, range)| range.start < page_range.end)
        {
            add(
                range,
                if Some(index) == self.active {
                    0xff821099
                } else {
                    0xffda0066
                },
            );
        }
        add(&self.selection, 0x388aff66);
        highlights
    }
}

impl PdfView {
    pub(super) fn load_text(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.source(cx) else {
            return;
        };
        let count = self.layout.pages.len();
        let task = cx.background_spawn(async move { TextLayer::load(source.path(), count) });
        self.text.loading = Some(cx.spawn(async move |view, cx| {
            let result = task.await;
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| {
                    view.text.loading = None;
                    match result {
                        Ok(layer) => view.text.layer = Arc::new(layer),
                        Err(error) => view.text.error = Some(error),
                    }
                    cx.emit(SearchEvent::MatchesInvalidated);
                    cx.notify();
                })
            }
        }));
    }

    fn reveal(&mut self, range: Range<usize>) {
        let Some((page, rect)) = self.text.layer.boxes(range).next() else {
            return;
        };
        let Some(layout) = self.layout.pages.get(page) else {
            return;
        };
        let x = (self.layout.width - layout.width) / 2. + rect.left + rect.width / 2.;
        let y = layout.top + rect.top + rect.height / 2.;
        self.scroll.set_offset(gpui::point(
            gpui::px(self.horizontal.offset(x)),
            gpui::px(self.vertical.offset(y)),
        ));
    }
}

impl EventEmitter<SearchEvent> for PdfView {}

impl SearchableItem for PdfView {
    type Match = Range<usize>;

    fn supported_options(&self) -> SearchOptions {
        SearchOptions {
            case: true,
            word: true,
            regex: true,
            ..Default::default()
        }
    }

    fn get_matches(&self, _: &mut Window, _: &mut App) -> (Vec<Self::Match>, SearchToken) {
        (self.text.matches.clone(), SearchToken::default())
    }

    fn clear_matches(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.text.matches.clear();
        self.text.active = None;
        cx.notify();
    }

    fn update_matches(
        &mut self,
        matches: &[Self::Match],
        active: Option<usize>,
        _: SearchToken,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.text.matches != matches;
        if changed {
            self.text.matches = matches.to_vec();
        }
        self.text.active = active;
        if changed && let Some(range) = active.and_then(|i| matches.get(i)) {
            self.reveal(range.clone());
        }
        cx.notify();
    }

    fn query_suggestion(
        &mut self,
        seed: Option<SeedQuerySetting>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let seed = seed.unwrap_or_else(|| {
            editor::EditorSettings::get_global(cx).seed_search_query_from_cursor
        });
        if matches!(seed, SeedQuerySetting::Never) {
            return String::new();
        }
        self.text.selected().to_owned()
    }

    fn activate_match(
        &mut self,
        index: usize,
        matches: &[Self::Match],
        _: SearchToken,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(range) = matches.get(index) {
            self.text.active = Some(index);
            self.reveal(range.clone());
            cx.notify();
        }
    }

    fn select_matches(
        &mut self,
        _: &[Self::Match],
        _: SearchToken,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }
    fn replace(
        &mut self,
        _: &Self::Match,
        _: &SearchQuery,
        _: SearchToken,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn find_matches(
        &mut self,
        query: Arc<SearchQuery>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Vec<Self::Match>> {
        let layer = self.text.layer.clone();
        cx.background_spawn(async move { query.search_str(&layer.source) })
    }

    fn active_match_index(
        &mut self,
        direction: Direction,
        matches: &[Self::Match],
        _: SearchToken,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if matches.is_empty() {
            return None;
        }
        if let Some(index) = self.text.active
            && self.text.matches == matches
            && index < matches.len()
        {
            return Some(index);
        }
        let offset = if !self.text.selection.is_empty() {
            self.text.selection.start
        } else {
            self.text
                .layer
                .page_range(self.page.saturating_sub(1))
                .map_or(0, |range| range.start)
        };
        Some(match direction {
            Direction::Next => matches.partition_point(|m| m.start < offset) % matches.len(),
            Direction::Prev => matches
                .partition_point(|m| m.start <= offset)
                .checked_sub(1)
                .unwrap_or(matches.len() - 1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{Document, layout::DocumentLayout};
    use gpui::{Image, ImageFormat, KeyBinding, Modifiers, MouseButton, TestAppContext, point, px};
    use project::ProjectPath;
    use settings::{SettingsStore, WorktreeId};
    use util::rel_path::rel_path;

    #[gpui::test]
    async fn select_copy_and_navigate_pdf_text(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            cx.bind_keys([KeyBinding::new(
                "ctrl-c",
                editor::actions::Copy,
                Some("PdfView"),
            )]);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            let document = cx.new(|_| Document {
                path: ProjectPath {
                    worktree_id: WorktreeId::from_usize(1),
                    path: rel_path("sample.pdf").into(),
                },
                absolute: "sample.pdf".into(),
                entry: None,
            });
            let mut view = PdfView::new(document, 1, 1., cx);
            view.loading = None;
            view.layout = DocumentLayout::new(vec![(600., 800.); 2]);
            view.text.layer = Arc::new(TextLayer::parse(
                concat!(
                    "5\t1\t0\t0\t0\t0\t100\t100\t100\t20\t100\tТекст\n",
                    "5\t2\t0\t0\t0\t0\t100\t300\t100\t20\t100\tтекст\n"
                ),
                2,
            ));
            for index in 0..2 {
                let image = Arc::new(Image::from_bytes(
                    ImageFormat::Pnm,
                    b"P3\n1 1\n255\n255 255 255\n".to_vec(),
                ));
                image.claim_asset(cx);
                view.images
                    .insert(index, Ok(crate::pdf::PageImage::Asset(image)));
            }
            view.focus.focus(window, cx);
            view
        });
        cx.run_until_parked();
        let (start, end) = cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let view = view.read(cx);
            let scale = view.vertical.scale;
            assert!(scale > 0.);
            let origin = view.scroll.viewport().origin + view.scroll.offset();
            let position = |x| {
                origin
                    + point(
                        px(view.horizontal.padding + x * scale),
                        px(view.vertical.padding + 110. * scale),
                    )
            };
            (position(101.), position(199.))
        });
        cx.simulate_mouse_move(start, None, Modifiers::none());
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.simulate_keystrokes("ctrl-c");
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("Текст")
        );

        let query = SearchQuery::text(
            "ТЕКСТ",
            false,
            false,
            false,
            Default::default(),
            Default::default(),
            false,
            None,
        )
        .expect("valid query");
        let matches = cx
            .update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.find_matches(Arc::new(query), window, cx)
                })
            })
            .await;
        assert_eq!(matches.len(), 2);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.text.selection = 0..0;
                let token = SearchToken::default();
                view.update_matches(&matches, Some(0), token, window, cx);
                view.activate_match(1, &matches, token, window, cx);
                view.update_layout();
                assert_eq!(view.page, 2);
                assert_eq!(view.text.highlights(0).len(), 1);
                assert_eq!(view.text.highlights(1).len(), 1);
                assert_ne!(
                    view.text.highlights(0).first().map(|h| h.1),
                    view.text.highlights(1).first().map(|h| h.1)
                );
                view.clear_matches(window, cx);
                assert!(view.text.highlights(1).is_empty());
            })
        });
    }
}
