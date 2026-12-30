//! Where everything is in the candidate window, in pixels: plain
//! arithmetic, tested on every platform. `window` measures the text with
//! the font it draws with, asks this module where things go, and draws
//! them there.
//!
//! The window is a flyout in Windows 11's manner: a frame, a little room
//! inside it, one slot per entry, and under them a line for the position
//! (`3/12`). The list of suggestions has a lower line there instead, in
//! smaller text, that says which key picks from it or takes an entry off it;
//! it and the column of the numbers have their room whether they show
//! anything or not, so that the window and the entries stay where they are
//! while the user goes through the list. The selected entry has a rounded
//! fill and, except in high contrast, a short mark in the accent colour at
//! its left, as Windows 11's lists have. A list of more than one page has two buttons
//! at the left of that line, for the previous and the next page. The
//! language model's candidate has a small star at the right end of its
//! row, for which a list that has it is a little wider. The entries of the
//! block of forms at the end of the candidates (`すべてカタカナ`, …) have
//! their label there instead, right-aligned, and a list that shows one is
//! wide enough for its widest label after its widest entry. Under all that, a
//! note may follow, after a thin line across the window: the lines that
//! say the application runs an older version of tsubame, or that private
//! mode has ended (`notice`), which the window is as wide as it needs to be for. Every size is given at 96
//! DPI and scaled to the window's DPI.
//!
//! [`Layout::hit`] says what a point of the window is: an entry, one of
//! the buttons, or nothing. [`place`] says where on screen the window
//! goes, next to the text it is for and inside the monitor's work area.

/// A rectangle in the window's client coordinates: left, top, right,
/// bottom. Pixel `x` covers `x..x + 1`.
pub type Rect = [i32; 4];

/// The text's size in points.
pub const FONT_POINTS: i32 = 11;
/// The size of the text of the line under the suggestions.
pub const HINT_POINTS: i32 = 9;

/// The sizes that depend on the DPI, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    /// The window's edge, drawn inside it.
    pub frame: i32,
    /// Room between the edge and the entries.
    pub inset: i32,
    /// The height of an entry, and of the line under the entries.
    pub slot: i32,
    /// Room above and below the selected entry's fill, inside its slot.
    pub fill_inset: i32,
    /// The rounding of the fill's corners.
    pub radius: i32,
    /// The selection mark: width and height.
    pub mark: (i32, i32),
    /// Room between the fill's edges and the text.
    pub padding: i32,
    /// Room between an entry's number and its text, and between the text
    /// the window is for and the window.
    pub gap: i32,
    /// The font's height (its em) in pixels.
    pub font: i32,
    /// The same of the line under the suggestions, and the height of that
    /// line.
    pub hint_font: i32,
    /// See [`Metrics::hint_font`].
    pub hint: i32,
    /// The star of the language model's candidate: its width and height.
    pub star: i32,
}

/// Scales a size given at 96 DPI, rounding to the nearest pixel.
pub fn scale(value: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi } as i32;
    (value * dpi + 48) / 96
}

/// The sizes at `dpi` (0 counts as 96).
pub fn metrics(dpi: u32) -> Metrics {
    let s = |value| scale(value, dpi);
    let dpi = if dpi == 0 { 96 } else { dpi } as i32;
    Metrics {
        frame: 1,
        inset: s(4),
        slot: s(28),
        fill_inset: s(2),
        radius: s(4),
        mark: (s(3), s(16)),
        padding: s(10),
        gap: s(2),
        font: (FONT_POINTS * dpi + 36) / 72,
        hint_font: (HINT_POINTS * dpi + 36) / 72,
        hint: s(22),
        // Odd: its centre is a pixel's, so each point ends in one pixel
        // (an even square gives it blunt tips two pixels wide).
        star: s(13) | 1,
    }
}

/// What was measured of the entries, with the window's font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Measured {
    /// How many entries there are.
    pub rows: usize,
    /// The width of the widest number, 0 if the entries are never numbered.
    pub number: i32,
    /// The width of the widest entry.
    pub widest: i32,
    /// The width of the line under the entries, if there is one.
    pub footer: Option<i32>,
    /// Whether that line has the buttons for the previous and the next
    /// page (it is there whenever they are).
    pub pages: bool,
    /// The line under the suggestions, if they have one: the width of the
    /// widest text it can say, and the height of a line of that text.
    pub hint: Option<(i32, i32)>,
    /// The height of a line of text in the font.
    pub line: i32,
    /// Whether an entry has the star of the language model's candidate.
    pub star: bool,
    /// The width of the widest label at the end of an entry's row, 0 if
    /// no entry has one. (The model's candidate is never in the block of
    /// forms, so a row has a star or a label, not both.)
    pub label: i32,
    /// The note under the list, if there is one: the width of its widest
    /// line, and how many lines it has.
    pub note: Option<(i32, usize)>,
}

/// Where everything goes, for one list at one DPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The window's width, frame included.
    pub width: i32,
    /// The window's height, frame included.
    pub height: i32,
    /// The sizes at the window's DPI.
    pub metrics: Metrics,
    /// What was measured of the list.
    pub measured: Measured,
}

impl Layout {
    /// Lays out the list `measured` with the sizes `metrics`.
    pub fn new(metrics: Metrics, measured: Measured) -> Layout {
        let m = metrics;
        let edge = m.frame + m.inset;
        let number = if measured.number > 0 {
            measured.number + m.gap * 4
        } else {
            0
        };
        let buttons = if measured.pages {
            2 * button(m) + m.gap * 4
        } else {
            0
        };
        let star = if measured.star { m.gap * 4 + m.star } else { 0 };
        let label = if measured.label > 0 {
            label_gap(m) + measured.label
        } else {
            0
        };
        let width = (2 * edge + 2 * m.padding + number + measured.widest + star.max(label))
            .max(2 * edge + 2 * m.padding + buttons + measured.footer.unwrap_or(0))
            .max(2 * edge + 2 * m.padding + number + measured.hint.map_or(0, |(width, _)| width))
            .max(2 * edge + 2 * m.padding + measured.note.map_or(0, |(width, _)| width))
            .max(m.slot * 4);
        let height = 2 * edge + lines_height(m, &measured) + note_height(m, &measured);
        Layout {
            width,
            height,
            metrics,
            measured,
        }
    }

    /// The slot of entry `index`; `index == rows` is the line under them.
    pub fn slot(&self, index: usize) -> Rect {
        let m = self.metrics;
        let edge = m.frame + m.inset;
        let top = edge + m.slot * index as i32;
        [edge, top, self.width - edge, top + m.slot]
    }

    /// The fill under entry `index` when it is selected.
    pub fn fill(&self, index: usize) -> Rect {
        let [left, top, right, bottom] = self.slot(index);
        let inset = self.metrics.fill_inset;
        [left, top + inset, right, bottom - inset]
    }

    /// The selection mark beside entry `index`: at the fill's left edge,
    /// centred on it.
    pub fn mark(&self, index: usize) -> Rect {
        let [left, top, _, bottom] = self.fill(index);
        let (width, height) = self.metrics.mark;
        let height = height.min(bottom - top);
        let top = top + (bottom - top - height) / 2;
        [left, top, left + width, top + height]
    }

    /// The star beside entry `index`: at the right end of its slot, inside
    /// the fill's padding, centred on the slot.
    pub fn star(&self, index: usize) -> Rect {
        let [_, top, right, bottom] = self.slot(index);
        let size = self.metrics.star;
        let right = right - self.metrics.padding;
        let top = top + (bottom - top - size) / 2;
        [right - size, top, right, top + size]
    }

    /// Where the labels of the entries end: they are right-aligned at the
    /// end of their rows, inside the fill's padding.
    pub fn label_right(&self) -> i32 {
        self.slot(0)[2] - self.metrics.padding
    }

    /// Where the numbers start.
    pub fn number_x(&self) -> i32 {
        self.slot(0)[0] + self.metrics.padding
    }

    /// Where the entries' text starts.
    pub fn text_x(&self) -> i32 {
        let number = if self.measured.number > 0 {
            self.measured.number + self.metrics.gap * 4
        } else {
            0
        };
        self.number_x() + number
    }

    /// Where the text of slot `index` starts from the top: centred in it.
    pub fn text_y(&self, index: usize) -> i32 {
        let [_, top, _, bottom] = self.slot(index);
        top + (bottom - top - self.measured.line) / 2
    }

    /// Where the right-aligned text of the line under the entries ends.
    pub fn footer_right(&self) -> i32 {
        self.slot(0)[2] - self.metrics.padding
    }

    /// The top of the note's thin line, at the top of the note: just under
    /// the slots, `None` if there is no note.
    pub fn note_rule(&self) -> Option<i32> {
        self.measured.note?;
        let m = self.metrics;
        Some(m.frame + m.inset + lines_height(m, &self.measured) + m.gap)
    }

    /// Where line `index` of the note starts from the top.
    pub fn note_y(&self, index: usize) -> Option<i32> {
        let m = self.metrics;
        Some(self.note_rule()? + m.gap * 3 + index as i32 * (self.measured.line + m.gap))
    }

    /// Where the note's lines start: where the numbers do.
    pub fn note_x(&self) -> i32 {
        self.number_x()
    }

    /// The line under the entries, if there is one.
    pub fn footer(&self) -> Option<Rect> {
        (self.measured.footer.is_some() || self.measured.pages)
            .then(|| self.slot(self.measured.rows))
    }

    /// Where the text of the line under the suggestions starts from the top,
    /// if there is one: centred in its line. It starts at
    /// [`Layout::text_x`], as the entries do, and so stays in its place
    /// while the window grows with them.
    pub fn hint_y(&self) -> Option<i32> {
        let (_, line) = self.measured.hint?;
        let top = self.slot(self.measured.rows)[1];
        Some(top + (self.metrics.hint - line) / 2)
    }

    /// The button for the previous page, if the list has pages.
    pub fn previous(&self) -> Option<Rect> {
        if !self.measured.pages {
            return None;
        }
        let m = self.metrics;
        let [left, top, _, bottom] = self.slot(self.measured.rows);
        let size = button(m);
        let top = top + (bottom - top - size) / 2;
        Some([left, top, left + size, top + size])
    }

    /// The button for the next page, if the list has pages.
    pub fn next(&self) -> Option<Rect> {
        let [_, top, right, bottom] = self.previous()?;
        let left = right + self.metrics.gap * 2;
        Some([left, top, left + (right - self.previous()?[0]), bottom])
    }

    /// What is at `(x, y)`, in the window's client coordinates.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let inside =
            |[left, top, right, bottom]: Rect| x >= left && x < right && y >= top && y < bottom;
        if let Some(index) = (0..self.measured.rows).find(|&index| inside(self.slot(index))) {
            return Some(Hit::Entry(index));
        }
        if self.previous().is_some_and(inside) {
            return Some(Hit::Previous);
        }
        if self.next().is_some_and(inside) {
            return Some(Hit::Next);
        }
        None
    }
}

/// What a point of the window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// Entry `n` of the list, from 0.
    Entry(usize),
    /// The button for the previous page.
    Previous,
    /// The button for the next page.
    Next,
}

/// The height of the entries and of the line under them.
fn lines_height(m: Metrics, measured: &Measured) -> i32 {
    let slots = measured.rows as i32 + i32::from(measured.footer.is_some() || measured.pages);
    m.slot * slots + measured.hint.map_or(0, |_| m.hint)
}

/// The height of the note under the list (none: 0): a gap, its thin line,
/// a little room, its lines, and room under them.
fn note_height(m: Metrics, measured: &Measured) -> i32 {
    measured.note.map_or(0, |(_, lines)| {
        m.gap * 8 + lines as i32 * (measured.line + m.gap)
    })
}

/// The room between an entry's text and its label: wider than the one
/// before the star, so that the label reads as a note about the entry and
/// not as more of its text.
fn label_gap(m: Metrics) -> i32 {
    m.gap * 8
}

/// The size of a page button: square, as high as a selected entry's fill.
fn button(m: Metrics) -> i32 {
    m.slot - 2 * m.fill_inset
}

/// Where a window of `width` by `height` goes for text at `anchor`, in
/// screen coordinates (left, top): under the text, `gap` below it, if it
/// fits above the bottom of `work` (the work area of the monitor the text
/// is on), else above the text if it fits there, else as low as it fits.
/// It starts at the text's left edge and moves left as far as it must to
/// stay inside `work`, and never past its left edge. Monitors left of or
/// above the primary one have negative coordinates; nothing here assumes
/// otherwise.
pub fn place(anchor: Rect, work: Rect, width: i32, height: i32, gap: i32) -> (i32, i32) {
    let [left, top, _, bottom] = anchor;
    let [work_left, work_top, work_right, work_bottom] = work;
    let below = bottom + gap;
    let above = top - gap - height;
    let y = if below + height <= work_bottom || above < work_top {
        below
    } else {
        above
    };
    let y = y.clamp(work_top, (work_bottom - height).max(work_top));
    let x = left.clamp(work_left, (work_right - width).max(work_left));
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_star_has_room_at_the_end_of_its_row() {
        for dpi in [96, 120, 144, 168, 192] {
            let m = metrics(dpi);
            // Centred on a pixel, so that its points are sharp.
            assert_eq!(m.star % 2, 1, "{dpi}");
            let measured = Measured {
                rows: 3,
                number: scale(8, dpi),
                widest: scale(120, dpi),
                footer: Some(scale(30, dpi)),
                line: scale(18, dpi),
                ..Measured::default()
            };
            let plain = Layout::new(m, measured);
            let starred = Layout::new(
                m,
                Measured {
                    star: true,
                    ..measured
                },
            );
            assert_eq!(starred.width, plain.width + m.gap * 4 + m.star);
            for index in 0..3 {
                let [left, top, right, bottom] = starred.star(index);
                let slot = starred.slot(index);
                // Inside its slot, after the widest text, centred.
                assert!(
                    left >= starred.text_x() + measured.widest + m.gap * 4,
                    "{dpi}"
                );
                assert!(right <= slot[2] - m.padding && top >= slot[1] && bottom <= slot[3]);
                assert!(((top - slot[1]) - (slot[3] - bottom)).abs() <= 1);
                assert_eq!((right - left, bottom - top), (m.star, m.star));
            }
        }
    }

    #[test]
    fn a_label_has_room_at_the_end_of_its_row() {
        for dpi in [96, 120, 144, 168, 192] {
            let m = metrics(dpi);
            let measured = Measured {
                rows: 9,
                number: scale(8, dpi),
                widest: scale(120, dpi),
                footer: Some(scale(30, dpi)),
                pages: true,
                line: scale(18, dpi),
                ..Measured::default()
            };
            let plain = Layout::new(m, measured);
            let label = scale(70, dpi);
            let labelled = Layout::new(m, Measured { label, ..measured });
            assert_eq!(labelled.width, plain.width + label_gap(m) + label, "{dpi}");
            // The label ends where the line under the entries does, and
            // starts after the widest entry with room between them.
            assert_eq!(labelled.label_right(), labelled.footer_right());
            assert!(
                labelled.label_right() - label
                    >= labelled.text_x() + measured.widest + label_gap(m),
                "{dpi}"
            );
            assert!(labelled.label_right() < labelled.slot(0)[2]);
            // A page with the model's star and a label is as wide as the
            // wider of the two needs, not both.
            let both = Layout::new(
                m,
                Measured {
                    label,
                    star: true,
                    ..measured
                },
            );
            assert_eq!(both.width, labelled.width, "{dpi}");
            // Labels change nothing else.
            assert_eq!(labelled.height, plain.height);
            assert_eq!(labelled.text_x(), plain.text_x());
        }
    }

    /// A monitor of 1920 by 1080 with the taskbar (48) at the bottom.
    const WORK: Rect = [0, 0, 1920, 1032];

    #[test]
    fn the_window_goes_under_the_text_where_it_fits() {
        let anchor = [100, 200, 160, 220];
        assert_eq!(place(anchor, WORK, 150, 300, 2), (100, 222));
    }

    #[test]
    fn at_the_bottom_of_the_screen_it_goes_above_the_text() {
        let anchor = [100, 900, 160, 920];
        let (x, y) = place(anchor, WORK, 150, 300, 2);
        assert_eq!((x, y), (100, 900 - 2 - 300));
        assert!(y + 300 <= anchor[1], "it covers the text");
    }

    #[test]
    fn at_the_right_edge_it_moves_left_to_stay_on_screen() {
        let anchor = [1850, 200, 1900, 220];
        let (x, _) = place(anchor, WORK, 150, 300, 2);
        assert_eq!(x, 1920 - 150);
    }

    #[test]
    fn text_partly_off_screen_still_gets_the_window_on_screen() {
        // Left of the work area, and below its bottom (a window dragged
        // half off the monitor).
        let (x, y) = place([-40, 1040, 20, 1060], WORK, 150, 300, 2);
        assert_eq!(x, 0);
        assert!(y >= 0 && y + 300 <= 1032, "y {y}");
    }

    #[test]
    fn monitors_left_of_and_above_the_primary_have_negative_coordinates() {
        // A monitor of 2560 by 1440 left of the primary one, its top 360
        // above the primary's.
        let work = [-2560, -360, 0, 1080];
        assert_eq!(
            place([-300, 100, -250, 120], work, 150, 300, 2),
            (-300, 122)
        );
        // At its right edge, the window stays on it, not on the primary.
        assert_eq!(place([-60, 100, -10, 120], work, 150, 300, 2).0, -150);
        // At its bottom, above the text.
        assert_eq!(
            place([-300, 1000, -250, 1020], work, 150, 300, 2).1,
            1000 - 302
        );
    }

    #[test]
    fn a_window_taller_than_the_screen_starts_at_its_top() {
        // Nowhere does it fit: it goes as high as the work area, which
        // keeps its top (the selected entry is near it) on screen.
        let (_, y) = place([100, 500, 160, 520], [0, 0, 800, 600], 150, 700, 2);
        assert_eq!(y, 0);
    }

    #[test]
    fn neither_below_nor_above_it_goes_as_low_as_it_fits() {
        // Text in the middle of a short screen: under it there is no room,
        // and above neither; the window covers the text rather than leave
        // the screen.
        let (_, y) = place([100, 250, 160, 270], [0, 0, 800, 600], 150, 400, 2);
        assert_eq!(y, 600 - 400);
    }

    fn nine() -> Measured {
        Measured {
            rows: 9,
            number: 8,
            widest: 60,
            footer: Some(30),
            line: 20,
            ..Measured::default()
        }
    }

    #[test]
    fn sizes_scale_with_the_dpi() {
        let at_100 = metrics(96);
        let at_200 = metrics(192);
        assert_eq!(at_200.slot, 2 * at_100.slot);
        assert_eq!(at_200.inset, 2 * at_100.inset);
        assert_eq!(metrics(0), at_100);
        // 150 %: 28 × 1.5 = 42, 3 × 1.5 = 4.5, rounded up.
        assert_eq!(metrics(144).slot, 42);
        assert_eq!(metrics(144).mark.0, 5);
        // The edge stays one pixel: Windows draws its own frames so too.
        assert_eq!(at_200.frame, 1);
        // 11 points: 14.67 pixels at 100 %, 22 at 150 %.
        assert_eq!(at_100.font, 15);
        assert_eq!(metrics(144).font, 22);
        // The line under the suggestions: smaller, and lower.
        assert_eq!((at_100.hint_font, at_100.hint), (12, 22));
        assert_eq!((metrics(144).hint_font, metrics(144).hint), (18, 33));
    }

    /// The list of suggestions, whose line says one thing or another, and
    /// whose numbers come with the selection: its size and the places of its
    /// entries depend on neither.
    #[test]
    fn the_line_under_the_suggestions_is_low_and_starts_with_the_entries() {
        for dpi in [96, 120, 144, 168, 192] {
            let m = metrics(dpi);
            let line = (layout_line(dpi)) as i32;
            let hint_line = (m.hint_font * 4 + 2) / 3;
            let list = Measured {
                rows: 5,
                number: scale(8, dpi),
                widest: scale(60, dpi),
                line,
                ..Measured::default()
            };
            let bare = Layout::new(m, list);
            let hint = scale(110, dpi);
            let hinted = Layout::new(
                m,
                Measured {
                    hint: Some((hint, hint_line)),
                    ..list
                },
            );
            assert_eq!(bare.hint_y(), None);
            assert_eq!(hinted.height, bare.height + m.hint, "{dpi}");
            assert!(m.hint < m.slot, "{dpi}");
            // Under the last entry, and inside the window with room left.
            let top = hinted.hint_y().unwrap();
            assert!(top >= hinted.slot(4)[3], "{dpi}");
            assert!(
                top + hint_line <= hinted.height - m.frame - m.inset,
                "{dpi}"
            );
            // The whole text fits, from where the entries start.
            assert!(
                hinted.text_x() + hint <= hinted.width - m.frame - m.inset - m.padding,
                "{dpi}"
            );
            assert_eq!(hinted.text_x(), bare.text_x());
            assert_eq!(hinted.slot(4)[1], bare.slot(4)[1]);
            // It is nothing to click, and a note goes under it.
            assert_eq!(hinted.hit(hinted.text_x() + 2, top + 2), None);
            let noted = Layout::new(
                m,
                Measured {
                    note: Some((scale(330, dpi), 2)),
                    ..hinted.measured
                },
            );
            assert!(noted.note_rule().unwrap() >= noted.hint_y().unwrap() + hint_line);
        }
    }

    #[test]
    fn the_window_holds_every_entry_and_the_line_under_them() {
        let layout = Layout::new(metrics(96), nine());
        let m = layout.metrics;
        assert_eq!(layout.height, 2 * (m.frame + m.inset) + 10 * m.slot);
        // The last slot, the line under the entries, ends where the room
        // inside the frame begins.
        assert_eq!(
            layout.footer().unwrap()[3],
            layout.height - m.frame - m.inset
        );
        // The widest entry fits between the text's start and the right
        // padding.
        assert!(layout.text_x() + 60 <= layout.width - m.frame - m.inset - m.padding);
        // Without the line under them, one slot less.
        let without = Layout::new(
            metrics(96),
            Measured {
                footer: None,
                ..nine()
            },
        );
        assert_eq!(without.height, layout.height - m.slot);
        assert_eq!(without.footer(), None);
    }

    #[test]
    fn a_short_list_is_still_wide_enough_for_its_footer() {
        let layout = Layout::new(
            metrics(96),
            Measured {
                rows: 1,
                number: 0,
                widest: 10,
                footer: Some(200),
                line: 20,
                ..Measured::default()
            },
        );
        let m = layout.metrics;
        assert!(layout.footer_right() - 200 >= layout.slot(0)[0] + m.padding);
        // Never narrower than four slots.
        let tiny = Layout::new(
            metrics(96),
            Measured {
                rows: 1,
                widest: 1,
                footer: None,
                ..Measured::default()
            },
        );
        assert_eq!(tiny.width, 4 * m.slot);
    }

    #[test]
    fn the_mark_and_the_fill_stay_inside_their_slot() {
        for dpi in [96, 120, 144, 168, 192, 288] {
            let layout = Layout::new(metrics(dpi), nine());
            for index in 0..9 {
                let slot = layout.slot(index);
                let fill = layout.fill(index);
                let mark = layout.mark(index);
                assert!(fill[1] >= slot[1] && fill[3] <= slot[3], "{dpi}");
                assert!(mark[1] >= fill[1] && mark[3] <= fill[3], "{dpi}");
                assert!(mark[0] == fill[0] && mark[2] < layout.number_x(), "{dpi}");
                // Slots follow one another without a gap or an overlap.
                if index > 0 {
                    assert_eq!(layout.slot(index - 1)[3], slot[1]);
                }
                // The text is centred: as much room above as below.
                let above = layout.text_y(index) - slot[1];
                let below = slot[3] - (layout.text_y(index) + 20);
                assert!((above - below).abs() <= 1, "{dpi}: {above} {below}");
            }
        }
    }

    #[test]
    fn a_list_of_pages_has_two_buttons_under_it_that_points_find() {
        for dpi in [96, 144, 192] {
            let layout = Layout::new(
                metrics(dpi),
                Measured {
                    pages: true,
                    ..nine()
                },
            );
            let footer = layout.footer().unwrap();
            let previous = layout.previous().unwrap();
            let next = layout.next().unwrap();
            // Side by side at the left of the line under the entries,
            // square, inside it, apart.
            assert_eq!(previous[0], footer[0]);
            assert!(previous[1] >= footer[1] && previous[3] <= footer[3]);
            assert_eq!(previous[2] - previous[0], previous[3] - previous[1]);
            assert_eq!(next[2] - next[0], previous[2] - previous[0]);
            assert!(next[0] > previous[2]);
            assert_eq!(next[1], previous[1]);
            // The position, right-aligned, does not reach them.
            assert!(layout.footer_right() - 30 > next[2], "{dpi}");
            // Points.
            let centre = |[l, t, r, b]: Rect| ((l + r) / 2, (t + b) / 2);
            let (x, y) = centre(previous);
            assert_eq!(layout.hit(x, y), Some(Hit::Previous));
            let (x, y) = centre(next);
            assert_eq!(layout.hit(x, y), Some(Hit::Next));
            for index in 0..9 {
                let (x, y) = centre(layout.slot(index));
                assert_eq!(layout.hit(x, y), Some(Hit::Entry(index)));
                // Every row of pixels of a slot is that entry.
                let [left, top, _, bottom] = layout.slot(index);
                assert_eq!(layout.hit(left, top), Some(Hit::Entry(index)));
                assert_eq!(layout.hit(left, bottom - 1), Some(Hit::Entry(index)));
            }
            // The frame, the room inside it, the position: nothing.
            assert_eq!(layout.hit(0, 0), None);
            assert_eq!(layout.hit(layout.width - 1, layout.height / 2), None);
            assert_eq!(
                layout.hit(layout.footer_right() - 2, (footer[1] + footer[3]) / 2),
                None
            );
            assert_eq!(layout.hit(layout.width / 2, layout.height - 1), None);
        }
        // Without pages, no buttons, and the line under the entries is
        // there only for what it says.
        let single = Layout::new(metrics(96), nine());
        assert_eq!((single.previous(), single.next()), (None, None));
        let (x, y) = (single.slot(0)[0] + 2, single.text_y(9) + 2);
        assert_eq!(single.hit(x, y), None);
        // A list whose footer is only the buttons is wide enough for them.
        let bare = Layout::new(
            metrics(96),
            Measured {
                pages: true,
                footer: None,
                ..nine()
            },
        );
        assert_eq!(
            bare.footer().unwrap()[3],
            bare.height - bare.metrics.frame - bare.metrics.inset
        );
        assert!(bare.next().unwrap()[2] <= bare.width - bare.metrics.frame - bare.metrics.inset);
    }

    #[test]
    fn entries_without_numbers_start_where_the_numbers_would() {
        // Wide enough entries that neither is as narrow as a window gets.
        let wide = Measured {
            widest: 200,
            ..nine()
        };
        let numbered = Layout::new(metrics(96), wide);
        let plain = Layout::new(metrics(96), Measured { number: 0, ..wide });
        assert_eq!(plain.text_x(), numbered.number_x());
        assert!(numbered.text_x() > numbered.number_x() + 8);
        assert!(plain.width < numbered.width);
    }

    #[test]
    fn a_note_goes_under_everything_and_the_window_is_wide_and_tall_enough_for_it() {
        for dpi in [96, 120, 144, 168, 192] {
            let m = metrics(dpi);
            let line = (layout_line(dpi)) as i32;
            let plain = Layout::new(m, Measured { line, ..nine() });
            let noted = Layout::new(
                m,
                Measured {
                    line,
                    note: Some((scale(330, dpi), 2)),
                    ..nine()
                },
            );
            assert_eq!(plain.note_rule(), None);
            assert_eq!(plain.note_y(0), None);
            // Under the footer, inside the window.
            let footer = noted.footer().unwrap();
            let rule = noted.note_rule().unwrap();
            assert!(rule >= footer[3], "{dpi}");
            let first = noted.note_y(0).unwrap();
            let second = noted.note_y(1).unwrap();
            assert!(first > rule, "{dpi}");
            assert_eq!(second - first, line + m.gap, "{dpi}");
            assert!(second + line <= noted.height - m.frame - m.inset, "{dpi}");
            // Taller by the note only; as wide as its widest line needs.
            assert_eq!(
                noted.height - plain.height,
                m.gap * 8 + 2 * (line + m.gap),
                "{dpi}"
            );
            assert!(
                noted.width - noted.note_x() - m.padding - m.frame - m.inset >= scale(330, dpi),
                "{dpi}"
            );
            // The entries start where they did (and reach as far as the
            // wider window).
            for index in 0..9 {
                let [left, top, right, bottom] = noted.slot(index);
                let [was_left, was_top, was_right, was_bottom] = plain.slot(index);
                assert_eq!((left, top, bottom), (was_left, was_top, was_bottom));
                assert!(right >= was_right);
                assert_eq!(
                    noted.hit(noted.number_x(), noted.text_y(index)),
                    Some(Hit::Entry(index))
                );
            }
            // The note is nothing to click.
            assert_eq!(noted.hit(noted.note_x() + 4, first + 2), None);
        }
    }

    #[test]
    fn a_narrow_note_does_not_make_the_window_wider() {
        let measured = Measured {
            note: Some((10, 2)),
            ..nine()
        };
        let m = metrics(96);
        assert_eq!(Layout::new(m, measured).width, Layout::new(m, nine()).width);
    }

    /// A line of the window's font at `dpi`, about as Yu Gothic UI has it.
    fn layout_line(dpi: u32) -> u32 {
        (metrics(dpi).font as u32 * 4).div_ceil(3)
    }
}
