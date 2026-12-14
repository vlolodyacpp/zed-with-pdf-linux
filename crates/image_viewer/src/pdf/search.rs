use super::{
    PdfView, poppler,
    text::{Rect, TextLayer},
};
use gpui::{App, AppContext as _, Context, EventEmitter, Task, Window};
use project::search::SearchQuery;
use settings::SeedQuerySetting;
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
        for (index, range) in self.matches.iter().enumerate() {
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
        let path = self.document.read(cx).absolute.clone();
        let count = self.layout.pages.len();
        let task = cx.background_spawn(async move {
            poppler::text(&path)
                .map(|data| TextLayer::parse(&String::from_utf8_lossy(&data), count))
        });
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
        _: &mut Context<Self>,
    ) -> String {
        if matches!(seed, Some(SeedQuerySetting::Never)) {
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
