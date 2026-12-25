//! The pixels of the mode button's icon, from the coverage of its glyph
//! (`modebar` has Windows draw the glyph).
//!
//! * **Ordinarily** the glyph is white with one pixel of half-transparent
//!   black around it, so that it can be read on a light taskbar as well as
//!   on a dark one ([`outline`]).
//! * **In private mode** it is the other way round: the glyph is dark on a
//!   white box with round corners, which fills the icon ([`boxed`]). It is
//!   told from the ordinary icon at the smallest size, and without colour.
//! * **When private mode was lost** the ordinary icon has a white disc with
//!   an exclamation mark at its lower right ([`marked`]), until the user has
//!   seen it.
//!
//! Every length is given for an icon of 16 by 16 pixels and grows with the
//! size. Pixels are 32-bit BGRA with straight alpha, `side` by `side`;
//! a coverage is 0 to 255 for each of them.

/// How much smaller the glyph is drawn in the box, in percent of the
/// ordinary size, so that it does not touch the box's sides.
pub const BOXED_PERCENT: i32 = 86;
/// The same beside the mark.
pub const MARKED_PERCENT: i32 = 92;
/// How far the glyph beside the mark moves to the left and up, in 1/16 of
/// a pixel of the 16-pixel icon.
pub const MARKED_SHIFT: (i32, i32) = (19, 10);

/// The dark of the glyph in the box and of the exclamation mark, a grey.
const DARK: f32 = 0x1B as f32;
/// The opacity of the dark edge around the box and the disc.
const EDGE: f32 = 0.55;

/// The glyph in white, and around it one pixel of black at half opacity.
pub fn outline(pixels: &mut [u32], coverage: &[u32], side: usize) {
    for y in 0..side {
        for x in 0..side {
            let glyph = coverage[y * side + x];
            // The most any neighbour is covered.
            let mut around = 0;
            for ny in y.saturating_sub(1)..=(y + 1).min(side - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(side - 1) {
                    around = around.max(coverage[ny * side + nx]);
                }
            }
            let alpha = glyph.max(around / 2);
            // White where the glyph is, black where only the outline is.
            let grey = (255 * glyph).checked_div(alpha).unwrap_or(0).min(255);
            pixels[y * side + x] = (alpha << 24) | (grey << 16) | (grey << 8) | grey;
        }
    }
}

/// The glyph in dark on a white box with round corners and a dark edge.
pub fn boxed(pixels: &mut [u32], coverage: &[u32], side: usize) {
    each(pixels, side, |x, y, _| {
        let glyph = coverage[y * side + x] as f32 / 255.0;
        let inside = covered(x, y, side, |x, y| in_box(x, y, 1.0, 2.5));
        Dot::CLEAR
            .under(
                0.0,
                EDGE * covered(x, y, side, |x, y| in_box(x, y, 0.0, 3.5)),
            )
            .under(255.0, inside)
            .under(DARK, glyph.min(inside))
    });
}

/// The glyph as [`outline`] has it, and over its lower right a white disc
/// with an exclamation mark.
pub fn marked(pixels: &mut [u32], coverage: &[u32], side: usize) {
    outline(pixels, coverage, side);
    let disc = |x: f32, y: f32, radius: f32| {
        let (x, y) = (x - 12.0, y - 11.6);
        x * x + y * y <= radius * radius
    };
    let sign = |x: f32, y: f32| {
        (11.3..12.7).contains(&x) && ((9.0..12.0).contains(&y) || (12.8..14.2).contains(&y))
    };
    each(pixels, side, |x, y, below| {
        // A gap, so that the disc stands apart from the glyph.
        let gap = covered(x, y, side, |x, y| disc(x, y, 5.0));
        Dot {
            alpha: below.alpha * (1.0 - gap),
            ..below
        }
        .under(0.0, EDGE * covered(x, y, side, |x, y| disc(x, y, 4.4)))
        .under(255.0, covered(x, y, side, |x, y| disc(x, y, 3.7)))
        .under(DARK, covered(x, y, side, sign))
    });
}

/// A pixel: a grey (0 to 255) and how opaque it is (0 to 1).
#[derive(Clone, Copy)]
struct Dot {
    grey: f32,
    alpha: f32,
}

impl Dot {
    const CLEAR: Dot = Dot {
        grey: 0.0,
        alpha: 0.0,
    };

    /// This with `grey` painted over it, `alpha` opaque.
    fn under(self, grey: f32, alpha: f32) -> Dot {
        let below = self.alpha * (1.0 - alpha);
        let whole = alpha + below;
        if whole <= 0.0 {
            return Dot::CLEAR;
        }
        Dot {
            grey: (grey * alpha + self.grey * below) / whole,
            alpha: whole,
        }
    }
}

/// Makes each pixel anew from where it is and what it was.
fn each(pixels: &mut [u32], side: usize, dot: impl Fn(usize, usize, Dot) -> Dot) {
    for y in 0..side {
        for x in 0..side {
            let pixel = &mut pixels[y * side + x];
            let was = Dot {
                grey: (*pixel & 0xFF) as f32,
                alpha: (*pixel >> 24) as f32 / 255.0,
            };
            let is = dot(x, y, was);
            let grey = is.grey.round().clamp(0.0, 255.0) as u32;
            let alpha = (is.alpha * 255.0).round().clamp(0.0, 255.0) as u32;
            *pixel = (alpha << 24) | (grey << 16) | (grey << 8) | grey;
        }
    }
}

/// How much of the pixel is in `shape`, which is given in the coordinates
/// of the 16-pixel icon: four by four points of it are tried.
fn covered(x: usize, y: usize, side: usize, shape: impl Fn(f32, f32) -> bool) -> f32 {
    const POINTS: usize = 4;
    let at = |pixel: usize, point: usize| {
        (pixel as f32 + (point as f32 + 0.5) / POINTS as f32) * 16.0 / side as f32
    };
    let mut within = 0;
    for down in 0..POINTS {
        for right in 0..POINTS {
            within += usize::from(shape(at(x, right), at(y, down)));
        }
    }
    within as f32 / (POINTS * POINTS) as f32
}

/// Whether a point is in the box that leaves `margin` on each side of the
/// icon and has corners of this radius.
fn in_box(x: f32, y: f32, margin: f32, radius: f32) -> bool {
    let beyond = |at: f32| {
        let (low, high) = (margin + radius, 16.0 - margin - radius);
        (low - at).max(at - high).max(0.0)
    };
    let (x, y) = (beyond(x), beyond(y));
    x * x + y * y <= radius * radius
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(pixel: u32) -> u32 {
        pixel >> 24
    }

    fn grey(pixel: u32) -> u32 {
        assert_eq!(pixel & 0xFF, (pixel >> 8) & 0xFF);
        assert_eq!(pixel & 0xFF, (pixel >> 16) & 0xFF);
        pixel & 0xFF
    }

    #[test]
    fn the_outline_is_dark_and_half_transparent_and_the_glyph_white() {
        // One covered pixel in the middle of 3 by 3.
        let mut coverage = vec![0u32; 9];
        coverage[4] = 255;
        let mut pixels = vec![0u32; 9];
        outline(&mut pixels, &coverage, 3);
        assert_eq!(pixels[4], 0xFFFF_FFFF);
        for index in [0, 1, 2, 3, 5, 6, 7, 8] {
            assert_eq!(pixels[index], 0x7F00_0000, "{index}");
        }
        // Nothing covered: nothing drawn.
        let mut pixels = vec![1u32; 4];
        outline(&mut pixels, &[0; 4], 2);
        assert_eq!(pixels, [0; 4]);
    }

    #[test]
    fn in_the_box_the_glyph_is_dark_on_white_at_every_size() {
        for side in [16, 20, 24, 32, 48, 96] {
            let mut coverage = vec![0u32; side * side];
            let middle = side / 2 * side + side / 2;
            coverage[middle] = 255;
            // Whatever was there before does not show.
            let mut pixels = vec![0x1234_5678; side * side];
            boxed(&mut pixels, &coverage, side);
            assert_eq!(pixels[middle], 0xFF1B_1B1B, "{side}");
            assert_eq!(pixels[middle - 2], 0xFFFF_FFFF, "{side}");
            // The corners are the taskbar's, the sides a dark edge.
            assert!(alpha(pixels[0]) < 0x40, "{side}: {:#x}", pixels[0]);
            let edge = pixels[side / 2 * side];
            assert!(
                alpha(edge) >= 0x80 && grey(edge) < 0x20,
                "{side}: {edge:#x}"
            );
            // The box is most of the icon.
            let white = pixels.iter().filter(|&&p| p == 0xFFFF_FFFF).count();
            assert!(white * 10 > side * side * 6, "{side}: {white}");
        }
    }

    #[test]
    fn the_mark_is_a_disc_with_a_sign_and_leaves_the_rest_of_the_glyph() {
        for side in [16, 20, 24, 32, 48, 96] {
            let coverage = vec![255u32; side * side];
            let mut pixels = vec![0; side * side];
            marked(&mut pixels, &coverage, side);
            let at = |x: f32, y: f32| {
                let to = |v: f32| (v * side as f32 / 16.0) as usize;
                pixels[to(y) * side + to(x)]
            };
            // The glyph at the upper left as ever.
            assert_eq!(at(2.0, 2.0), 0xFFFF_FFFF, "{side}");
            // The disc, and the sign in it.
            assert_eq!(at(10.0, 11.5), 0xFFFF_FFFF, "{side}");
            assert!(grey(at(12.0, 10.5)) < 0xA0, "{side}: {:#x}", at(12.0, 10.5));
            // The gap between them lets the taskbar through.
            assert!(alpha(at(8.6, 8.2)) < 0xFF, "{side}");
        }
    }
}
