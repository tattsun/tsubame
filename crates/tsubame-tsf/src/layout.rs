//! Where everything is in the candidate window, in pixels: plain
//! arithmetic, tested on every platform. `window` measures the text with
//! the font it draws with, asks this module where things go, and draws
//! them there.
//!
//! The window is a flyout in Windows 11's manner: a frame, a little room
//! inside it, one slot per entry, and under them a line for the position
//! (`3/12`) or a hint. The selected entry has a rounded fill and, except
//! in high contrast, a short mark in the accent colour at its left, as
//! Windows 11's lists have. Every size is given at 96 DPI and scaled to
//! the window's DPI.

/// A rectangle in the window's client coordinates: left, top, right,
/// bottom. Pixel `x` covers `x..x + 1`.
pub type Rect = [i32; 4];

/// The text's size in points.
pub const FONT_POINTS: i32 = 11;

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
    }
}

/// What was measured of the entries, with the window's font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Measured {
    /// How many entries there are.
    pub rows: usize,
    /// The width of the widest number, 0 if the entries are not numbered.
    pub number: i32,
    /// The width of the widest entry.
    pub widest: i32,
    /// The width of the line under the entries, if there is one.
    pub footer: Option<i32>,
    /// The height of a line of text in the font.
    pub line: i32,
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
        let width = (2 * edge + 2 * m.padding + number + measured.widest)
            .max(2 * edge + 2 * m.padding + measured.footer.unwrap_or(0))
            .max(m.slot * 4);
        let slots = measured.rows as i32 + i32::from(measured.footer.is_some());
        let height = 2 * edge + m.slot * slots;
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

    /// The line under the entries, if there is one.
    pub fn footer(&self) -> Option<Rect> {
        self.measured
            .footer
            .is_some()
            .then(|| self.slot(self.measured.rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nine() -> Measured {
        Measured {
            rows: 9,
            number: 8,
            widest: 60,
            footer: Some(30),
            line: 20,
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
}
