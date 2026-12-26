// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! The Preview button of the print dialog.

use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{cairo, gio, glib};

/// Answer the Preview button of `operation`'s dialog with the pages as a PDF in
/// the person's document viewer; `failed` hears why it could not be shown.
///
/// The preview has one page a sheet, in reading order, whatever the dialog's pages
/// per side, reverse and odd or even sheets. The PDF a viewer opened stays in the
/// temporary directory. Pages whose drawing `draw-page` defers are not waited for:
/// GTK does not tell a preview when they end.
///
/// GTK 4.24's own preview releases its surface twice when the operation runs
/// without blocking, which aborts the program.
pub fn preview_in_viewer(operation: &gtk::PrintOperation, failed: impl Fn(&str) + 'static) {
    let failed = Rc::new(failed);
    draw_preview(operation, move |drawn, parent| {
        let path = match drawn {
            Ok(path) => path,
            Err(reason) => return failed(&reason),
        };
        let failed = Rc::clone(&failed);
        gtk::FileLauncher::new(Some(&gio::File::for_path(&path))).launch(
            parent,
            gio::Cancellable::NONE,
            move |opened| {
                let Err(error) = opened else { return };
                remove(&path);
                if !error.matches(gtk::DialogError::Dismissed) {
                    failed(error.message());
                }
            },
        );
    });
}

/// The surface a preview draws on, and the window it was asked from.
struct Preview {
    pages: cairo::PdfSurface,
    parent: glib::WeakRef<gtk::Window>,
}

/// Draw the pages of each preview of `operation` into a file of its own, one a
/// main-loop turn, and give its path to `drawn`.
fn draw_preview(
    operation: &gtk::PrintOperation,
    drawn: impl Fn(Result<PathBuf, String>, Option<&gtk::Window>) + 'static,
) {
    let preview: Rc<RefCell<Option<Preview>>> = Rc::default();
    let drawn = Rc::new(drawn);
    let asked: Rc<RefCell<Option<gtk::PrintSettings>>> = Rc::default();
    operation.connect_preview({
        let (preview, asked) = (Rc::clone(&preview), Rc::clone(&asked));
        move |operation, _, context, parent| {
            let setup = context.page_setup();
            let pages = cairo::PdfSurface::for_stream(
                setup.paper_width(gtk::Unit::Points),
                setup.paper_height(gtk::Unit::Points),
                Vec::new(),
            );
            let (pages, cairo) = match pages.and_then(|it| Ok((cairo::Context::new(&it)?, it))) {
                Ok((cairo, pages)) => (pages, cairo),
                Err(error) => {
                    log::warn!("print preview: no surface to draw on: {error}");
                    return false;
                }
            };
            context.set_cairo_context(&cairo, 72.0, 72.0);
            // `render_page` draws every page in the first place of the first sheet
            // when a sheet has several, and a document of one sheet has no even one
            // to start from. GTK reads the settings after this handler.
            if let Some(settings) = operation.print_settings() {
                let single = settings.copy();
                single.set_number_up(1);
                single.set_page_set(gtk::PageSet::All);
                operation.set_print_settings(Some(&single));
                asked.replace(Some(settings));
            }
            let window = glib::WeakRef::new();
            window.set(parent);
            preview.replace(Some(Preview {
                pages,
                parent: window,
            }));
            true
        }
    });
    operation.connect_begin_print(move |operation, _| {
        if let Some(settings) = asked.take() {
            operation.set_print_settings(Some(&settings));
        }
    });
    operation.connect_done({
        let preview = Rc::clone(&preview);
        move |_, result| {
            if result != gtk::PrintOperationResult::Apply {
                preview.take();
            }
        }
    });
    operation.connect_got_page_size({
        let preview = Rc::clone(&preview);
        move |_, _, setup| {
            if let Some(preview) = &*preview.borrow() {
                let (width, height) = (
                    setup.paper_width(gtk::Unit::Points),
                    setup.paper_height(gtk::Unit::Points),
                );
                // A surface in error says so when it is finished.
                let _ = preview.pages.set_size(width, height);
            }
        }
    });
    operation.connect_ready(move |operation, _| {
        let operation = operation.clone();
        let (preview, drawn) = (Rc::clone(&preview), Rc::clone(&drawn));
        let mut page = 0;
        glib::idle_add_local(move || {
            if page < operation.n_pages() {
                if operation.is_selected(page) {
                    operation.render_page(page);
                }
                page += 1;
                return glib::ControlFlow::Continue;
            }
            operation.end_preview();
            if let Some(Preview { pages, parent }) = preview.take() {
                let drawn = Rc::clone(&drawn);
                glib::spawn_future_local(async move {
                    drawn(kept(&pages).await, parent.upgrade().as_ref());
                });
            }
            glib::ControlFlow::Break
        });
    });
}

/// Remove the pages of a preview nobody will read.
fn remove(path: &Path) {
    if let Err(error) = std::fs::remove_file(path) {
        log::warn!("print preview: {}: {error}", path.display());
    }
}

/// Finish `pages` and keep them in a file only the person reads.
async fn kept(pages: &cairo::PdfSurface) -> Result<PathBuf, String> {
    let pdf = pages
        .finish_output_stream()
        .map_err(|failed| failed.error.to_string())?;
    let pdf = pdf
        .downcast::<Vec<u8>>()
        .map_err(|_| "the pages were not kept".to_owned())?;
    gio::spawn_blocking(move || {
        let (file, path) =
            glib::file_open_tmp(Some("XXXXXX.pdf")).map_err(|error| error.to_string())?;
        match std::fs::File::from(file).write_all(&pdf) {
            Ok(()) => Ok(path),
            Err(error) => {
                remove(&path);
                Err(error.to_string())
            }
        }
    })
    .await
    .unwrap_or_else(|_| Err("the file was not written".to_owned()))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::testing::init;

    /// Preview `operation` without blocking, which is where GTK's own preview
    /// aborts, until it is done.
    fn previewed(operation: &gtk::PrintOperation) -> Option<Result<PathBuf, String>> {
        operation.set_allow_async(true);
        let ended = Rc::new(Cell::new(false));
        operation.connect_done({
            let ended = Rc::clone(&ended);
            move |_, _| ended.set(true)
        });
        let kept = Rc::new(RefCell::new(None));
        draw_preview(operation, {
            let kept = Rc::clone(&kept);
            move |drawn, _| {
                kept.replace(Some(drawn));
            }
        });
        operation
            .run(gtk::PrintOperationAction::Preview, None::<&gtk::Window>)
            .expect("the preview starts");
        let context = glib::MainContext::default();
        let start = std::time::Instant::now();
        while !ended.get() && start.elapsed().as_secs() < 10 {
            context.iteration(false);
        }
        assert!(ended.get(), "the operation never ended");
        // The file is written after the operation ends.
        let end = std::time::Instant::now();
        while kept.borrow().is_none() && end.elapsed().as_millis() < 1000 {
            context.iteration(false);
        }
        kept.take()
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn preview_draws_every_page() {
        init();
        let operation = gtk::PrintOperation::new();
        operation.set_n_pages(3);
        let settings = gtk::PrintSettings::new();
        settings.set_number_up(2);
        operation.set_print_settings(Some(&settings));
        let setup = gtk::PageSetup::new();
        setup.set_orientation(gtk::PageOrientation::Landscape);
        operation.set_default_page_setup(Some(&setup));
        operation.connect_draw_page(|_, context, _| {
            let cairo = context.cairo_context();
            cairo.rectangle(0.0, 0.0, context.width(), context.height());
            cairo.fill().expect("a page to draw on");
        });
        let path = previewed(&operation)
            .expect("the pages were drawn")
            .expect("a file");
        assert_eq!(operation.print_settings(), Some(settings));
        let info = std::process::Command::new("pdfinfo").arg(&path).output();
        std::fs::remove_file(&path).expect("the file is ours");
        let info = String::from_utf8(info.expect("poppler's pdfinfo").stdout).expect("text");
        let field = |name: &str| {
            let line = info.lines().find_map(|line| line.strip_prefix(name));
            line.expect("a field").trim().to_owned()
        };
        assert_eq!(field("Pages:"), "3");
        let size = field("Page size:");
        let size: Vec<f64> = size
            .split_whitespace()
            .filter_map(|word| word.parse().ok())
            .collect();
        assert!(size[0] > size[1], "a page on its side: {size:?}");
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn even_sheets_show_only_page() {
        init();
        let operation = gtk::PrintOperation::new();
        operation.set_n_pages(1);
        let settings = gtk::PrintSettings::new();
        settings.set_page_set(gtk::PageSet::Even);
        operation.set_print_settings(Some(&settings));
        let path = previewed(&operation).expect("the page was drawn");
        std::fs::remove_file(path.expect("a file")).expect("the file is ours");
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn cancelled_preview_opens_nothing() {
        init();
        let operation = gtk::PrintOperation::new();
        operation.set_n_pages(3);
        operation.connect_draw_page(|operation, _, _| operation.cancel());
        assert_eq!(previewed(&operation), None);
    }
}
