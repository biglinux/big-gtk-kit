// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! How big the items are: the cell, and the rows and columns fitted to
//! their names.

use std::rc::Rc;

use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::draw;
use crate::layout::{Flow, Metrics};
use crate::palette::Probes;
use crate::{Composition, Geometry};

use super::imp;

/// How far a summed width ([`crate::text_width::CharWidths`]) may fall
/// short of the laid-out one: a name within this of its box is laid out to
/// tell whether it fits on one line.
const SUMMED_SHORT_BY: f32 = 2.0;

/// `measures` with the items at `gone` replaced by `new`, in place when nothing
/// else holds them: rows appended one at a time copy none of the earlier ones.
fn spliced<T: Clone>(
    mut measures: Rc<Vec<T>>,
    gone: std::ops::Range<usize>,
    new: Vec<T>,
) -> Rc<Vec<T>> {
    Rc::make_mut(&mut measures).splice(gone, new);
    measures
}

impl imp::ItemView {
    /// Drops what the items measured of themselves; it is stale.
    pub(super) fn forget_measures(&self) {
        self.natural_widths.replace(None);
        self.titles.replace(None);
        self.title_lines.replace(None);
    }

    /// `metrics` with each row as tall as its tallest item, in an icon
    /// grid whose names may take several lines.
    fn fitted_rows(&self, metrics: Metrics) -> Metrics {
        let geometry = self.geometry.borrow().clone();
        // Under headings every line is the cell's height: the runs are
        // laid out by `layout::Sections`, which does not fit rows.
        if !matches!(geometry.flow, Flow::RowMajor { .. })
            || geometry.composition != Composition::Stacked
            || geometry.title_lines < 2
            || !self.sections.borrow().starts.is_empty()
        {
            return metrics;
        }
        let (pitch_x, pitch_y) = metrics.cell_size();
        let words = draw::text_box(&geometry, (pitch_x, pitch_y), false).width();
        let Some(lines) = self.lines_at(&geometry, words) else {
            return metrics;
        };
        let (title, caption) = self.line_heights.get();
        // The height of each count of lines, worked out once.
        let heights: Vec<f32> = (1..=geometry.title_lines)
            .map(|count| {
                let mut shape = geometry.clone();
                shape.title_lines = count;
                draw::cell_height(&shape, title, caption)
            })
            .collect();
        metrics.fit_rows(|position| {
            let count = lines
                .get(position as usize)
                .copied()
                .unwrap_or(geometry.title_lines);
            heights[usize::from(count.clamp(1, geometry.title_lines)) - 1]
        })
    }

    /// How many lines each name takes in words `width` pixels wide.
    ///
    /// A name narrower than the width on one line is one line, which is
    /// most names; only the others are laid out at the width, so a window
    /// being resized pays for its long names rather than for all of them.
    fn lines_at(&self, geometry: &Geometry, width: f32) -> Option<Rc<Vec<u8>>> {
        if let Some((at, lines)) = self.title_lines.borrow().as_ref()
            && at.round() == width.round()
        {
            return Some(lines.clone());
        }
        let titles = self.titles()?;
        let lines =
            Rc::new(self.count_lines(geometry, width, &titles, 0..self.model()?.n_items())?);
        self.title_lines.replace(Some((width, lines.clone())));
        Some(lines)
    }

    /// [`Self::lines_at`] for the items at `positions`, whose one-line widths
    /// `titles` holds.
    fn count_lines(
        &self,
        geometry: &Geometry,
        width: f32,
        titles: &[f32],
        positions: std::ops::Range<u32>,
    ) -> Option<Vec<u8>> {
        let (model, presenter) = (self.model()?, self.presenter.borrow().clone()?);
        let context = self
            .probes
            .borrow()
            .as_ref()
            .map_or_else(|| self.obj().pango_context(), Probes::title_context);
        let lines = positions
            .map(|position| {
                let single = titles.get(position as usize).copied().unwrap_or(0.0);
                if single + SUMMED_SHORT_BY <= width {
                    return 1;
                }
                let Some(item) = model.item(position) else {
                    return 1;
                };
                let title = presenter.title(position, &crate::view::presented(&item));
                let layout = draw::title_layout(&context, geometry, &title, width);
                u8::try_from(layout.line_count()).unwrap_or(u8::MAX)
            })
            .collect();
        Some(lines)
    }

    /// How wide each item's name is on one line.
    fn titles(&self) -> Option<Rc<Vec<f32>>> {
        if let Some(titles) = self.titles.borrow().clone() {
            return Some(titles);
        }
        let count = self.model()?.n_items();
        let titles = Rc::new(self.measure_titles(0..count)?);
        self.titles.replace(Some(titles.clone()));
        Some(titles)
    }

    /// [`Self::titles`] for the items at `positions`.
    fn measure_titles(&self, positions: std::ops::Range<u32>) -> Option<Vec<f32>> {
        let (model, presenter) = (self.model()?, self.presenter.borrow().clone()?);
        let context = self
            .probes
            .borrow()
            .as_ref()
            .map_or_else(|| self.obj().pango_context(), Probes::title_context);
        let layout = pango::Layout::new(&context);
        let mut widths = self.title_chars.borrow_mut();
        let titles = positions
            .map(|position| {
                model.item(position).map_or(0.0, |item| {
                    widths.measure(
                        &layout,
                        &presenter.title(position, &crate::view::presented(&item)),
                    )
                })
            })
            .collect();
        Some(titles)
    }

    /// Keep what the items measured of themselves across a change of the
    /// model: `removed` items at `position` gave way to `added` ones, and only
    /// those are measured. A load that adds its rows a batch at a time would
    /// otherwise measure every row again for each batch.
    pub(super) fn splice_measures(&self, position: u32, removed: u32, added: u32) {
        let Some(count) = self.model().map(|model| model.n_items() as usize) else {
            self.forget_measures();
            return;
        };
        // Nothing to keep, and a view nobody sees never has to measure it.
        if added as usize == count {
            self.forget_measures();
            return;
        }
        let new = position..position + added;
        let gone = position as usize..(position + removed) as usize;
        let fits = |len: usize| len + new.len() == count + gone.len() && gone.end <= len;
        let titles = self
            .titles
            .take()
            .filter(|old| fits(old.len()))
            .and_then(|old| {
                Some(spliced(
                    old,
                    gone.clone(),
                    self.measure_titles(new.clone())?,
                ))
            });
        let lines = self
            .title_lines
            .take()
            .filter(|(_, old)| fits(old.len()))
            .zip(titles.as_ref())
            .and_then(|((width, old), titles)| {
                let geometry = self.geometry.borrow().clone();
                let new = self.count_lines(&geometry, width, titles, new.clone())?;
                Some((width, spliced(old, gone.clone(), new)))
            });
        let natural = self
            .natural_widths
            .take()
            .filter(|old| fits(old.len()))
            .and_then(|old| {
                Some(spliced(
                    old,
                    gone.clone(),
                    self.measure_natural(new.clone())?,
                ))
            });
        self.titles.replace(titles);
        self.title_lines.replace(lines);
        self.natural_widths.replace(natural);
    }

    /// Measure the items at `positions` again, whose words may have changed.
    /// Whether the layout has to follow.
    pub(super) fn remeasure(&self, positions: std::ops::Range<u32>) -> bool {
        let at = positions.start as usize..positions.end as usize;
        // The copies go before the splice, which would copy what they share.
        let same = {
            let titles = self.titles.borrow().clone();
            let natural = self.natural_widths.borrow().clone();
            let lines = self.title_lines.borrow().clone();
            titles.as_ref().is_none_or(|old| {
                old.get(at.clone()) == self.measure_titles(positions.clone()).as_deref()
            }) && natural.is_none_or(|old| {
                old.get(at.clone()) == self.measure_natural(positions.clone()).as_deref()
            }) && lines.zip(titles).is_none_or(|((width, old), titles)| {
                let geometry = self.geometry.borrow().clone();
                old.get(at.clone())
                    == self
                        .count_lines(&geometry, width, &titles, positions.clone())
                        .as_deref()
            })
        };
        if !same {
            let count = positions.end - positions.start;
            self.splice_measures(positions.start, count, count);
        }
        !same
    }

    /// `metrics` with each column as wide as its widest item, in a column
    /// flow; as it is otherwise. Never wider than the viewport, where a
    /// name that long is ellipsized anyway.
    pub(super) fn fitted(&self, metrics: Metrics) -> Metrics {
        let metrics = self.fitted_rows(metrics);
        // A card is as wide as its cell whatever its words: they wrap inside it.
        let geometry = self.geometry.borrow();
        if geometry.flow != Flow::ColumnMajor || geometry.composition == Composition::Card {
            return metrics;
        }
        drop(geometry);
        let Some(widths) = self.natural_widths() else {
            return metrics;
        };
        let widest = self.obj().width() as f32;
        metrics.fit_columns(|position| {
            let width = widths.get(position as usize).copied().unwrap_or(1.0);
            if widest > 0.0 {
                width.min(widest)
            } else {
                width
            }
        })
    }

    /// How wide each item would be with its whole name on one line.
    fn natural_widths(&self) -> Option<Rc<Vec<f32>>> {
        if let Some(widths) = self.natural_widths.borrow().clone() {
            return Some(widths);
        }
        let count = self.model()?.n_items();
        let widths = Rc::new(self.measure_natural(0..count)?);
        self.natural_widths.replace(Some(widths.clone()));
        Some(widths)
    }

    /// [`Self::natural_widths`] for the items at `positions`.
    fn measure_natural(&self, positions: std::ops::Range<u32>) -> Option<Vec<f32>> {
        let (model, presenter) = (self.model()?, self.presenter.borrow().clone()?);
        let probes = self.probes.borrow();
        let (title_context, caption_context) = match probes.as_ref() {
            Some(probes) => (probes.title_context(), probes.caption_context()),
            None => (self.obj().pango_context(), self.obj().pango_context()),
        };
        drop(probes);
        let geometry = self.geometry.borrow().clone();
        let (picture, _) = geometry.picture();
        // The words' box starts after the margin, the padding, the picture
        // and the gap, and ends a padding and a margin before the cell does
        // (`draw::text_box`); a pixel more for the rounding of each. A view
        // that draws no words keeps no gap for them (`draw::fill_box`).
        let words_gap = if geometry.draws_words() {
            geometry.gap as f32
        } else {
            0.0
        };
        let around = 2.0 * geometry.margin.1 as f32
            + 2.0 * geometry.padding as f32
            + picture
            + words_gap
            + 2.0;
        let title_layout = pango::Layout::new(&title_context);
        let caption_layout = pango::Layout::new(&caption_context);
        let mut title_chars = self.title_chars.borrow_mut();
        let mut caption_chars = self.caption_chars.borrow_mut();
        let widths = positions
            .map(|position| {
                let Some(item) = model.item(position) else {
                    return 1.0;
                };
                let item = crate::view::presented(&item);
                let title = if geometry.title_lines > 0 {
                    title_chars.measure(&title_layout, &presenter.title(position, &item))
                } else {
                    0.0
                };
                let subtitle = if geometry.subtitle {
                    presenter
                        .subtitle(position, &item)
                        .map_or(0.0, |text| caption_chars.measure(&caption_layout, &text))
                } else {
                    0.0
                };
                around + title.max(subtitle)
            })
            .collect();
        Some(widths)
    }

    pub(crate) fn cell_size(&self) -> (f32, f32) {
        let geometry = self.geometry.borrow();
        let (title, caption) = self.line_heights.get();
        // A list with columns is as wide as its columns.
        let width = if geometry.columns.is_empty() {
            geometry.cell_width
        } else {
            geometry
                .columns
                .iter()
                .map(|column| column.width)
                .sum::<i32>()
                + 2 * geometry.margin.1
        };
        (
            width.max(1) as f32,
            draw::cell_height(&geometry, title, caption),
        )
    }
}
