//! The model sees a shrunk picture of the screen. Every tool speaks in that picture's
//! coordinates; this is the one place that converts to and from real screen pixels.

/// Longest side of the picture sent to the model. Bigger costs more and is slower.
pub const MAX_SIDE: u32 = 1568;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// Where this screen's top-left corner is on the whole desktop: (0, 0) for the main screen,
    /// something else (negative too) for a screen beside it.
    pub left: i32,
    pub top: i32,
    pub screen_w: u32,
    pub screen_h: u32,
    pub image_w: u32,
    pub image_h: u32,
}

impl Scale {
    /// The main screen, or the only one.
    pub fn for_screen(screen_w: u32, screen_h: u32) -> Self {
        Self::for_area(0, 0, screen_w, screen_h)
    }

    /// One screen out of several: its corner on the desktop and its size.
    pub fn for_area(left: i32, top: i32, screen_w: u32, screen_h: u32) -> Self {
        let (screen_w, screen_h) = (screen_w.max(1), screen_h.max(1));
        let longest = screen_w.max(screen_h);
        if longest <= MAX_SIDE {
            return Self { left, top, screen_w, screen_h, image_w: screen_w, image_h: screen_h };
        }
        let ratio = MAX_SIDE as f64 / longest as f64;
        Self {
            left,
            top,
            screen_w,
            screen_h,
            image_w: ((screen_w as f64 * ratio).round() as u32).max(1),
            image_h: ((screen_h as f64 * ratio).round() as u32).max(1),
        }
    }

    pub fn to_screen(&self, x: i32, y: i32) -> (i32, i32) {
        let sx = (x as f64 + 0.5) * self.screen_w as f64 / self.image_w as f64;
        let sy = (y as f64 + 0.5) * self.screen_h as f64 / self.image_h as f64;
        (
            self.left + (sx as i32).clamp(0, self.screen_w as i32 - 1),
            self.top + (sy as i32).clamp(0, self.screen_h as i32 - 1),
        )
    }

    pub fn to_image(&self, x: i32, y: i32) -> (i32, i32) {
        let ix = (x - self.left) as f64 * self.image_w as f64 / self.screen_w as f64;
        let iy = (y - self.top) as f64 * self.image_h as f64 / self.screen_h as f64;
        (ix as i32, iy as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_beside_the_main_one_keeps_its_place_on_the_desktop() {
        // A 1920x1080 screen to the left of the main one.
        let s = Scale::for_area(-1920, 0, 1920, 1080);
        assert_eq!((s.image_w, s.image_h), (1568, 882));
        let (x, y) = s.to_screen(784, 441);
        assert!((x - -960).abs() <= 2 && (y - 540).abs() <= 2, "{x},{y}");
        assert_eq!(s.to_image(-960, 540), (784, 441));
        // The corners stay on that screen.
        assert_eq!(s.to_screen(0, 0), (-1920, 0));
        assert_eq!(s.to_screen(5000, 5000), (-1, 1079));
    }

    #[test]
    fn small_screen_is_not_scaled() {
        let s = Scale::for_screen(1280, 720);
        assert_eq!((s.image_w, s.image_h), (1280, 720));
        assert_eq!(s.to_screen(100, 200), (100, 200));
    }

    #[test]
    fn qhd_shrinks_to_max_side() {
        let s = Scale::for_screen(2560, 1440);
        assert_eq!((s.image_w, s.image_h), (1568, 882));
    }

    #[test]
    fn round_trip_stays_within_one_image_pixel() {
        let s = Scale::for_screen(2560, 1440);
        for (x, y) in [(0, 0), (784, 441), (1567, 881), (10, 870)] {
            let (sx, sy) = s.to_screen(x, y);
            let (bx, by) = s.to_image(sx, sy);
            assert!((bx - x).abs() <= 1 && (by - y).abs() <= 1, "{x},{y} -> {bx},{by}");
        }
    }

    #[test]
    fn out_of_range_is_clamped_to_screen() {
        let s = Scale::for_screen(2560, 1440);
        assert_eq!(s.to_screen(99999, -5), (2559, 0));
    }
}
