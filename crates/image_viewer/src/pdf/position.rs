use db::{kvp::KeyValueStore, uuid::Uuid};
use gpui::{App, Global, Task};
use std::{collections::BTreeMap, path::Path, time::Duration};
use util::ResultExt as _;

const NAMESPACE: &str = "pdf_reading_page";
const SAVE_DELAY: Duration = Duration::from_millis(300);

// A pending save must outlive its tab and be visible to an immediate reopen.
#[derive(Default)]
struct PendingPages(BTreeMap<Uuid, (usize, Task<()>)>);

impl Global for PendingPages {}

fn key(path: &Path) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_URL, path.as_os_str().as_encoded_bytes())
}

pub(super) fn load(path: &Path, cx: &App) -> usize {
    let id = key(path);
    if let Some((page, _)) = cx
        .try_global::<PendingPages>()
        .and_then(|pages| pages.0.get(&id))
    {
        return *page;
    }
    KeyValueStore::global(cx)
        .scoped(NAMESPACE)
        .read(&id.to_string())
        .log_err()
        .flatten()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1)
        .max(1)
}

async fn save(db: &KeyValueStore, id: Uuid, page: usize) {
    let store = db.scoped(NAMESPACE);
    if page == 1 {
        store.delete(id.to_string()).await.log_err();
    } else {
        store
            .write(id.to_string(), page.to_string())
            .await
            .log_err();
    }
}

fn flush(cx: &mut App) -> impl Future<Output = ()> + use<> {
    let pages = std::mem::take(&mut cx.global_mut::<PendingPages>().0);
    let db = KeyValueStore::global(cx);
    async move {
        for (id, (page, task)) in pages {
            drop(task);
            save(&db, id, page).await;
        }
    }
}

pub(super) fn remember(path: &Path, page: usize, cx: &mut App) {
    if !cx.has_global::<PendingPages>() {
        cx.set_global(PendingPages::default());
        cx.on_app_quit(flush).detach();
    }
    let id = key(path);
    let db = KeyValueStore::global(cx);
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(SAVE_DELAY).await;
        save(&db, id, page).await;
        cx.update(|cx| {
            cx.global_mut::<PendingPages>().0.remove(&id);
        });
    });
    cx.global_mut::<PendingPages>().0.insert(id, (page, task));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{Document, PdfView, layout::DocumentLayout};
    use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
    use project::ProjectPath;
    use settings::{SettingsStore, WorktreeId};
    use util::rel_path::rel_path;

    #[gpui::test]
    async fn flush_latest_page_per_path_on_quit(cx: &mut TestAppContext) {
        let first = Path::new("/one/book.pdf");
        let second = Path::new("/two/book.pdf");
        cx.update(|cx| {
            cx.set_global(db::AppDatabase::test_new());
            assert_eq!(load(first, cx), 1);
            remember(first, 2, cx);
            remember(second, 7, cx);
            remember(first, 9, cx);
            assert_eq!(load(first, cx), 9);
        });
        cx.update(flush).await;
        cx.update(|cx| {
            assert_eq!(load(first, cx), 9);
            assert_eq!(load(second, cx), 7);
            remember(first, 1, cx);
        });
        cx.update(flush).await;
        cx.read(|cx| {
            assert_eq!(load(first, cx), 1);
            assert_eq!(load(second, cx), 7);
        });
    }

    fn open_book(
        cx: &mut TestAppContext,
        pages: usize,
    ) -> (Entity<PdfView>, &mut VisualTestContext) {
        let (view, window_cx) = cx.add_window_view(|window, cx| {
            let document = cx.new(|_| Document {
                path: ProjectPath {
                    worktree_id: WorktreeId::from_usize(1),
                    path: rel_path("book.pdf").into(),
                },
                absolute: "/test/book.pdf".into(),
                entry: None,
            });
            let mut view = PdfView::open(document, cx);
            view.loading = None;
            view.layout = DocumentLayout::new(vec![(600., 800.); pages]);
            for index in 0..pages {
                view.images.insert(index, Err("Test page".into()));
            }
            view.focus.focus(window, cx);
            view
        });
        window_cx.run_until_parked();
        window_cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        (view, window_cx)
    }

    #[gpui::test]
    async fn reopen_after_navigation_and_document_shortening(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(db::AppDatabase::test_new());
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        });
        let (view, window_cx) = open_book(cx, 6);
        window_cx.simulate_keystrokes("end");
        window_cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(view.read(cx).page, 6);
            window.remove_window();
        });
        drop(view);
        cx.run_until_parked();
        let (view, window_cx) = open_book(cx, 6);
        window_cx.update(|window, cx| {
            assert_eq!(view.read(cx).page, 6);
            window.remove_window();
        });
        drop(view);
        cx.run_until_parked();
        cx.executor().advance_clock(SAVE_DELAY);
        cx.run_until_parked();
        cx.read(|cx| {
            assert!(cx.global::<PendingPages>().0.is_empty());
            assert_eq!(load(Path::new("/test/book.pdf"), cx), 6);
        });
        let (view, window_cx) = open_book(cx, 3);
        window_cx.update(|_, cx| assert_eq!(view.read(cx).page, 3));
    }
}
