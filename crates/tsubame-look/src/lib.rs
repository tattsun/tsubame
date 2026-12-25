//! The colours and shapes of tsubame's windows on Windows: colours, the
//! two palettes of the Windows 11 look and the one of high contrast, and
//! anti-aliased rounded shapes on the pixels of a 32-bit bitmap.
//!
//! The settings program draws its controls with this, and the text service
//! its candidate window, so that the two look alike. Nothing here calls
//! the operating system, so it is tested on every platform; the windows
//! put it on the screen.
#![forbid(unsafe_code)]

/// A colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(value: u32) -> Rgb {
        Rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }

    /// As GDI's COLORREF (0x00BBGGRR).
    pub fn colorref(self) -> u32 {
        u32::from(self.0) | (u32::from(self.1) << 8) | (u32::from(self.2) << 16)
    }

    pub fn from_colorref(value: u32) -> Rgb {
        Rgb(value as u8, (value >> 8) as u8, (value >> 16) as u8)
    }

    /// As a pixel of a 32-bit bitmap (0x00RRGGBB).
    pub fn pixel(self) -> u32 {
        (u32::from(self.0) << 16) | (u32::from(self.1) << 8) | u32::from(self.2)
    }

    fn from_pixel(pixel: u32) -> Rgb {
        Rgb((pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8)
    }

    /// `self` laid over `under` with opacity `alpha` (0 to 1).
    pub fn over(self, under: Rgb, alpha: f32) -> Rgb {
        let mix =
            |a: u8, b: u8| (f32::from(a) * alpha + f32::from(b) * (1.0 - alpha)).round() as u8;
        Rgb(
            mix(self.0, under.0),
            mix(self.1, under.1),
            mix(self.2, under.2),
        )
    }
}

/// The underline of text the language model changed, in a composition:
/// Windows' default accent blue. The text service cannot know the colour
/// of the application's page, so one colour serves light and dark pages
/// alike; this one stands out from white and from Windows' dark
/// background (`#202020`) by more than 3 to 1, the contrast WCAG asks of
/// a mark that means something. Never used in high contrast, where the
/// application's own colours are kept.
pub const MODEL_LINE: Rgb = Rgb::hex(0x0078D4);

/// How far the sides of [`Canvas::sparkle`] curve in: the exponent of
/// `|x|^p + |y|^p = r^p` (1 is a diamond, smaller is thinner points).
const SPARKLE: f32 = 0.6;

/// A rectangle in pixels: left, top, right, bottom. Pixel `x` covers
/// `x..x + 1`, so a rectangle from 0 to 10 covers ten pixels exactly.
pub type Rect = [f32; 4];

/// `rect` grown by `by` on every side (shrunk if negative).
pub fn outset(rect: Rect, by: f32) -> Rect {
    [rect[0] - by, rect[1] - by, rect[2] + by, rect[3] + by]
}

/// The pixels of a bitmap, top row first, seen through a window: what is
/// drawn at `(x, y)` lands on pixel `(x - origin.0, y - origin.1)`. A
/// control paints the dialog's background under it this way, with the
/// dialog's coordinates.
#[derive(Debug)]
pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    pub height: usize,
    pub origin: (f32, f32),
}

impl Canvas<'_> {
    pub fn fill(&mut self, color: Rgb) {
        self.pixels.fill(color.pixel());
    }

    pub fn get(&self, x: usize, y: usize) -> Rgb {
        Rgb::from_pixel(self.pixels[y * self.width + x])
    }

    /// Paints every pixel of `area` with `color`, as much as `coverage`
    /// says (0 to 1) for the pixel's centre.
    fn shape(&mut self, area: Rect, color: Rgb, coverage: impl Fn(f32, f32) -> f32) {
        let (ox, oy) = self.origin;
        let clamp = |v: f32, max: usize| (v.max(0.0) as usize).min(max);
        let left = clamp((area[0] - ox).floor(), self.width);
        let top = clamp((area[1] - oy).floor(), self.height);
        let right = clamp((area[2] - ox).ceil(), self.width);
        let bottom = clamp((area[3] - oy).ceil(), self.height);
        for y in top..bottom {
            for x in left..right {
                let alpha = coverage(x as f32 + 0.5 + ox, y as f32 + 0.5 + oy);
                if alpha <= 0.0 {
                    continue;
                }
                let index = y * self.width + x;
                let under = Rgb::from_pixel(self.pixels[index]);
                self.pixels[index] = color.over(under, alpha.min(1.0)).pixel();
            }
        }
    }

    /// A filled rectangle with rounded corners.
    pub fn round_rect(&mut self, rect: Rect, radius: f32, color: Rgb) {
        self.shape(rect, color, |x, y| coverage(distance(x, y, rect, radius)));
    }

    /// The outline of a rectangle with rounded corners, `width` pixels
    /// wide, inside `rect`.
    pub fn round_rect_stroke(&mut self, rect: Rect, radius: f32, width: f32, color: Rgb) {
        self.round_rect_stroke_in(rect, radius, width, color, rect);
    }

    /// The part of that outline inside `area`: a control's darker lower
    /// edge is its outline below a line.
    pub fn round_rect_stroke_in(
        &mut self,
        rect: Rect,
        radius: f32,
        width: f32,
        color: Rgb,
        area: Rect,
    ) {
        let inner = outset(rect, -width);
        let inner_radius = (radius - width).max(0.0);
        let area = [
            area[0].max(rect[0]),
            area[1].max(rect[1]),
            area[2].min(rect[2]),
            area[3].min(rect[3]),
        ];
        if area[0] >= area[2] || area[1] >= area[3] {
            return;
        }
        self.shape(area, color, |x, y| {
            let outside = coverage(distance(x, y, rect, radius));
            let inside = if inner[0] < inner[2] && inner[1] < inner[3] {
                coverage(distance(x, y, inner, inner_radius))
            } else {
                0.0
            };
            outside - inside
        });
    }

    /// A straight line from `from` to `to`, `width` pixels wide, with
    /// round ends: the strokes of a chevron.
    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Rgb) {
        let half = width / 2.0;
        let area = [
            from.0.min(to.0) - half,
            from.1.min(to.1) - half,
            from.0.max(to.0) + half,
            from.1.max(to.1) + half,
        ];
        self.shape(area, color, |x, y| {
            coverage(segment_distance(x, y, from, to) - half)
        });
    }

    /// A four-pointed star, its points `radius` from the centre and its
    /// sides curved in (✦): the mark of the language model's candidate.
    /// Drawn as a shape, so it looks the same in every font and at every
    /// size.
    pub fn sparkle(&mut self, cx: f32, cy: f32, radius: f32, color: Rgb) {
        if radius <= 0.0 {
            return;
        }
        // Four by four samples a pixel: the edges are curves.
        const OFFSETS: [f32; 4] = [-0.375, -0.125, 0.125, 0.375];
        let area = [cx - radius, cy - radius, cx + radius, cy + radius];
        self.shape(area, color, |x, y| {
            let mut inside = 0u8;
            for dy in OFFSETS {
                for dx in OFFSETS {
                    let u = ((x + dx - cx) / radius).abs();
                    let v = ((y + dy - cy) / radius).abs();
                    if u.powf(SPARKLE) + v.powf(SPARKLE) <= 1.0 {
                        inside += 1;
                    }
                }
            }
            f32::from(inside) / 16.0
        });
    }

    /// A filled circle.
    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, color: Rgb) {
        let area = [cx - radius, cy - radius, cx + radius, cy + radius];
        self.shape(area, color, |x, y| {
            coverage(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - radius)
        });
    }
}

/// The signed distance from a point to a rounded rectangle: negative
/// inside.
fn distance(x: f32, y: f32, rect: Rect, radius: f32) -> f32 {
    let [left, top, right, bottom] = rect;
    let radius = radius
        .min((right - left) / 2.0)
        .min((bottom - top) / 2.0)
        .max(0.0);
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    let qx = (x - cx).abs() - ((right - left) / 2.0 - radius);
    let qy = (y - cy).abs() - ((bottom - top) / 2.0 - radius);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}

/// The distance from a point to the segment from `a` to `b`.
fn segment_distance(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 {
        0.0
    } else {
        (((x - a.0) * dx + (y - a.1) * dy) / length).clamp(0.0, 1.0)
    };
    let (px, py) = (a.0 + t * dx, a.1 + t * dy);
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

/// How much of a pixel a shape covers, from the distance of the pixel's
/// centre to the shape's edge.
fn coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

/// The colours of the windows: WinUI's theme resources for Windows 11,
/// laid over the background where they are translucent (GDI draws
/// opaque colours only). In high contrast the system's colours are used
/// instead ([`Palette::high_contrast`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// The window, around the cards (Mica's colour without the wallpaper).
    pub background: Rgb,
    /// A card, and a dialog's content above its row of buttons.
    pub card: Rgb,
    pub card_hover: Rgb,
    pub card_pressed: Rgb,
    pub card_stroke: Rgb,
    pub text: Rgb,
    pub text_secondary: Rgb,
    pub text_disabled: Rgb,
    /// A button, a drop-down list.
    pub control: Rgb,
    pub control_hover: Rgb,
    pub control_pressed: Rgb,
    pub control_disabled: Rgb,
    pub control_stroke: Rgb,
    /// The darker lower edge of a control.
    pub control_stroke_bottom: Rgb,
    /// A text field.
    pub field: Rgb,
    pub field_stroke_bottom: Rgb,
    pub accent: Rgb,
    pub accent_hover: Rgb,
    pub accent_pressed: Rgb,
    pub on_accent: Rgb,
    /// A switch or a check box that is off.
    pub toggle_off: Rgb,
    pub toggle_stroke: Rgb,
    pub nav_hover: Rgb,
    pub nav_selected: Rgb,
    pub nav_selected_text: Rgb,
    /// An open list; the candidate window.
    pub flyout: Rgb,
    /// The edge of a flyout: WinUI's control stroke laid over it. (Its
    /// flyout stroke is a shadow's colour, which disappears on a dark
    /// application.)
    pub flyout_stroke: Rgb,
    /// An entry of a list on a flyout under the pointer, and the selected
    /// one: WinUI's subtle fills (tertiary and secondary) over the flyout.
    pub list_hover: Rgb,
    pub list_selected: Rgb,
    pub list_selected_text: Rgb,
    pub focus_outer: Rgb,
    pub focus_inner: Rgb,
    pub high_contrast: bool,
}

impl Palette {
    pub const fn light() -> Palette {
        Palette {
            background: Rgb::hex(0xF3F3F3),
            card: Rgb::hex(0xFBFBFB),
            card_hover: Rgb::hex(0xF6F6F6),
            card_pressed: Rgb::hex(0xF5F5F5),
            card_stroke: Rgb::hex(0xE5E5E5),
            text: Rgb::hex(0x1A1A1A),
            text_secondary: Rgb::hex(0x5D5D5D),
            text_disabled: Rgb::hex(0xA0A0A0),
            control: Rgb::hex(0xFEFEFE),
            control_hover: Rgb::hex(0xF9F9F9),
            control_pressed: Rgb::hex(0xF5F5F5),
            control_disabled: Rgb::hex(0xF5F5F5),
            control_stroke: Rgb::hex(0xE5E5E5),
            control_stroke_bottom: Rgb::hex(0xCCCCCC),
            field: Rgb::hex(0xFFFFFF),
            field_stroke_bottom: Rgb::hex(0x868686),
            accent: Rgb::hex(0x005FB8),
            accent_hover: Rgb::hex(0x196EBF),
            accent_pressed: Rgb::hex(0x327EC5),
            on_accent: Rgb::hex(0xFFFFFF),
            toggle_off: Rgb::hex(0xF5F5F5),
            toggle_stroke: Rgb::hex(0x8B8B8B),
            nav_hover: Rgb::hex(0xEAEAEA),
            nav_selected: Rgb::hex(0xEAEAEA),
            nav_selected_text: Rgb::hex(0x1A1A1A),
            flyout: Rgb::hex(0xF9F9F9),
            flyout_stroke: Rgb::hex(0xEAEAEA),
            list_hover: Rgb::hex(0xF3F3F3),
            list_selected: Rgb::hex(0xF0F0F0),
            list_selected_text: Rgb::hex(0x1A1A1A),
            focus_outer: Rgb::hex(0x1A1A1A),
            focus_inner: Rgb::hex(0xFFFFFF),
            high_contrast: false,
        }
    }

    pub const fn dark() -> Palette {
        Palette {
            background: Rgb::hex(0x202020),
            card: Rgb::hex(0x2B2B2B),
            card_hover: Rgb::hex(0x323232),
            card_pressed: Rgb::hex(0x282828),
            card_stroke: Rgb::hex(0x1D1D1D),
            text: Rgb::hex(0xFFFFFF),
            text_secondary: Rgb::hex(0xCFCFCF),
            text_disabled: Rgb::hex(0x787878),
            control: Rgb::hex(0x373737),
            control_hover: Rgb::hex(0x3C3C3C),
            control_pressed: Rgb::hex(0x323232),
            control_disabled: Rgb::hex(0x2F2F2F),
            control_stroke: Rgb::hex(0x434343),
            control_stroke_bottom: Rgb::hex(0x3A3A3A),
            field: Rgb::hex(0x2D2D2D),
            field_stroke_bottom: Rgb::hex(0x9A9A9A),
            accent: Rgb::hex(0x60CDFF),
            accent_hover: Rgb::hex(0x5BBDEA),
            accent_pressed: Rgb::hex(0x56AED7),
            on_accent: Rgb::hex(0x000000),
            toggle_off: Rgb::hex(0x272727),
            toggle_stroke: Rgb::hex(0x9E9E9E),
            nav_hover: Rgb::hex(0x2D2D2D),
            nav_selected: Rgb::hex(0x2D2D2D),
            nav_selected_text: Rgb::hex(0xFFFFFF),
            flyout: Rgb::hex(0x2C2C2C),
            flyout_stroke: Rgb::hex(0x3E3E3E),
            list_hover: Rgb::hex(0x343434),
            list_selected: Rgb::hex(0x383838),
            list_selected_text: Rgb::hex(0xFFFFFF),
            focus_outer: Rgb::hex(0xFFFFFF),
            focus_inner: Rgb::hex(0x000000),
            high_contrast: false,
        }
    }

    /// High contrast: the colours the user's scheme gives windows, text,
    /// buttons, selected things and what cannot be used, and nothing else.
    pub fn high_contrast(system: &SystemColors) -> Palette {
        let SystemColors {
            window,
            window_text,
            button,
            button_text,
            highlight,
            highlight_text,
            gray_text,
        } = *system;
        Palette {
            background: window,
            card: window,
            card_hover: window,
            card_pressed: window,
            card_stroke: window_text,
            text: window_text,
            text_secondary: window_text,
            text_disabled: gray_text,
            control: button,
            control_hover: button,
            control_pressed: button,
            control_disabled: button,
            control_stroke: button_text,
            control_stroke_bottom: button_text,
            field: window,
            field_stroke_bottom: window_text,
            accent: highlight,
            accent_hover: highlight,
            accent_pressed: highlight,
            on_accent: highlight_text,
            toggle_off: window,
            toggle_stroke: window_text,
            nav_hover: window,
            nav_selected: highlight,
            nav_selected_text: highlight_text,
            flyout: window,
            flyout_stroke: window_text,
            list_hover: window,
            list_selected: highlight,
            list_selected_text: highlight_text,
            focus_outer: window_text,
            focus_inner: window,
            high_contrast: true,
        }
    }
}

/// The colours of a high contrast scheme that the windows use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemColors {
    pub window: Rgb,
    pub window_text: Rgb,
    pub button: Rgb,
    pub button_text: Rgb,
    pub highlight: Rgb,
    pub highlight_text: Rgb,
    pub gray_text: Rgb,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(pixels: &mut Vec<u32>, size: usize) -> Canvas<'_> {
        pixels.resize(size * size, 0);
        Canvas {
            pixels,
            width: size,
            height: size,
            origin: (0.0, 0.0),
        }
    }

    #[test]
    fn a_rectangle_without_corners_covers_its_pixels_exactly() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 10);
        c.round_rect([2.0, 2.0, 8.0, 8.0], 0.0, Rgb(255, 255, 255));
        assert_eq!(c.get(2, 2), Rgb(255, 255, 255));
        assert_eq!(c.get(7, 7), Rgb(255, 255, 255));
        assert_eq!(c.get(1, 5), Rgb(0, 0, 0));
        assert_eq!(c.get(8, 5), Rgb(0, 0, 0));
    }

    #[test]
    fn rounded_corners_are_partly_covered() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 20);
        c.round_rect([0.0, 0.0, 20.0, 20.0], 8.0, Rgb(200, 200, 200));
        // The corner pixel is outside the arc, the middle of an edge is
        // inside, and a pixel on the arc is in between.
        assert_eq!(c.get(0, 0), Rgb(0, 0, 0));
        assert_eq!(c.get(10, 0), Rgb(200, 200, 200));
        let arc = c.get(2, 2).0;
        assert!(arc > 0 && arc < 200, "{arc}");
    }

    #[test]
    fn a_stroke_leaves_the_inside_alone() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 20);
        c.round_rect_stroke([0.0, 0.0, 20.0, 20.0], 4.0, 1.0, Rgb(255, 0, 0));
        assert_eq!(c.get(10, 0), Rgb(255, 0, 0));
        assert_eq!(c.get(10, 10), Rgb(0, 0, 0));
        assert_eq!(c.get(10, 1), Rgb(0, 0, 0));
    }

    #[test]
    fn a_canvas_with_an_origin_shows_its_part_of_the_picture() {
        // A canvas for the pixels 10..20 of a picture: a shape from 0 to
        // 15 covers its first five columns.
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 10);
        c.origin = (10.0, 10.0);
        c.round_rect([0.0, 0.0, 15.0, 15.0], 0.0, Rgb(9, 9, 9));
        assert_eq!(c.get(4, 4), Rgb(9, 9, 9));
        assert_eq!(c.get(5, 4), Rgb(0, 0, 0));
        assert_eq!(c.get(4, 5), Rgb(0, 0, 0));
    }

    #[test]
    fn a_line_covers_the_pixels_along_it_and_nothing_beside() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 20);
        c.line((2.0, 10.5), (18.0, 10.5), 1.0, Rgb(255, 255, 255));
        // Along it, fully; a pixel away, not at all.
        assert_eq!(c.get(10, 10), Rgb(255, 255, 255));
        assert_eq!(c.get(10, 8), Rgb(0, 0, 0));
        assert_eq!(c.get(10, 12), Rgb(0, 0, 0));
        // Not past its round ends.
        assert_eq!(c.get(0, 10), Rgb(0, 0, 0));
        assert_eq!(c.get(19, 10), Rgb(0, 0, 0));
        // A slanted one passes through the pixels between its ends.
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 20);
        c.line((2.0, 2.0), (18.0, 18.0), 1.5, Rgb(200, 0, 0));
        assert_eq!(c.get(10, 10), Rgb(200, 0, 0));
        assert_eq!(c.get(15, 5), Rgb(0, 0, 0));
    }

    #[test]
    fn colours_convert_both_ways() {
        let color = Rgb::hex(0x005FB8);
        assert_eq!(color, Rgb(0x00, 0x5F, 0xB8));
        assert_eq!(color.colorref(), 0x00B8_5F00);
        assert_eq!(Rgb::from_colorref(color.colorref()), color);
        assert_eq!(
            Rgb(255, 255, 255).over(Rgb(0, 0, 0), 0.5),
            Rgb(128, 128, 128)
        );
    }

    #[test]
    fn a_stroke_can_be_drawn_in_part() {
        // Only the lower edge: the top stays as it was.
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 20);
        c.round_rect_stroke_in(
            [0.0, 0.0, 20.0, 20.0],
            4.0,
            1.0,
            Rgb(0, 0, 255),
            [0.0, 10.0, 20.0, 20.0],
        );
        assert_eq!(c.get(10, 19), Rgb(0, 0, 255));
        assert_eq!(c.get(10, 0), Rgb(0, 0, 0));
    }

    #[test]
    fn the_text_of_both_palettes_stands_out_from_their_cards() {
        // WCAG's contrast ratio, at least 4.5 for text and 3 for the
        // switch's outline.
        fn luminance(c: Rgb) -> f32 {
            let channel = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.039_28 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
        }
        fn ratio(a: Rgb, b: Rgb) -> f32 {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }
        let system = SystemColors {
            window: Rgb(0, 0, 0),
            window_text: Rgb(255, 255, 255),
            button: Rgb(0, 0, 0),
            button_text: Rgb(255, 255, 255),
            highlight: Rgb(0x1A, 0xEB, 0xFF),
            highlight_text: Rgb(0, 0, 0),
            gray_text: Rgb(0x3F, 0xF2, 0x3F),
        };
        for p in [
            Palette::light(),
            Palette::dark(),
            Palette::high_contrast(&system),
        ] {
            assert!(ratio(p.text, p.card) >= 4.5, "{p:?}");
            assert!(ratio(p.text_secondary, p.card) >= 4.5, "{p:?}");
            assert!(ratio(p.text, p.field) >= 4.5, "{p:?}");
            assert!(ratio(p.on_accent, p.accent) >= 4.5, "{p:?}");
            assert!(ratio(p.toggle_stroke, p.card) >= 3.0, "{p:?}");
            // The candidate window.
            assert!(ratio(p.text, p.flyout) >= 4.5, "{p:?}");
            assert!(ratio(p.text_secondary, p.flyout) >= 4.5, "{p:?}");
            assert!(ratio(p.text, p.list_hover) >= 4.5, "{p:?}");
            assert!(ratio(p.list_selected_text, p.list_selected) >= 4.5, "{p:?}");
            // The mark beside the selected candidate; high contrast has
            // the highlight instead.
            assert!(
                p.high_contrast || ratio(p.accent, p.list_selected) >= 3.0,
                "{p:?}"
            );
            // The mark of the model's candidate, on its row selected or
            // not (high contrast draws it in the text's colour).
            assert!(p.high_contrast || ratio(p.accent, p.flyout) >= 3.0, "{p:?}");
        }
        // The underline of what the model changed, on a light page and on
        // a dark one, and on the candidate window's own backgrounds.
        for page in [
            Rgb::hex(0xFFFFFF),
            Rgb::hex(0x000000),
            Palette::dark().background,
            Palette::light().flyout,
            Palette::dark().flyout,
        ] {
            assert!(ratio(MODEL_LINE, page) >= 3.0, "{page:?}");
        }
    }

    #[test]
    fn a_sparkle_has_four_points_and_curved_sides() {
        let mut pixels = vec![0u32; 21 * 21];
        let mut c = Canvas {
            pixels: &mut pixels,
            width: 21,
            height: 21,
            origin: (0.0, 0.0),
        };
        let blue = Rgb(0, 0, 255);
        c.sparkle(10.5, 10.5, 10.0, blue);
        // The middle is full; the points reach out along both axes.
        assert_eq!(c.get(10, 10), blue);
        for (x, y) in [(10, 2), (10, 18), (2, 10), (18, 10)] {
            assert_ne!(c.get(x, y), Rgb(0, 0, 0), "({x}, {y})");
        }
        // The corners, and halfway to them, are empty: the sides curve in.
        for (x, y) in [(0, 0), (20, 20), (14, 14), (6, 6), (14, 6)] {
            assert_eq!(c.get(x, y), Rgb(0, 0, 0), "({x}, {y})");
        }
        // Nothing for no size.
        let before = c.pixels.to_vec();
        c.sparkle(10.5, 10.5, 0.0, Rgb(255, 0, 0));
        assert_eq!(c.pixels, &before[..]);
        // What it looks like, for a person reading the test.
        let art: String = (0..21)
            .map(|y| {
                (0..21)
                    .map(|x| match c.get(x, y).2 {
                        0 => ' ',
                        255 => '#',
                        _ => '+',
                    })
                    .collect::<String>()
                    + "\n"
            })
            .collect();
        println!("{art}");
    }
}
