//! The model sees a shrunk picture of the screen. Every tool speaks in that picture's
//! coordinates; this is the one place that converts to and from real screen pixels.

/// Longest side of the picture sent to the model. Bigger costs more and is slower.
pub const MAX_SIDE: u32 = 1568;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    pub screen_w: u32,
    pub screen_h: u32,
    pub image_w: u32,
    pub image_h: u32,
}

impl Scale {
    pub fn for_screen(screen_w: u32, screen_h: u32) -> Self {
        let longest = screen_w.max(screen_h).max(1);
        if longest <= MAX_SIDE {
            return Self { screen_w, screen_h, image_w: screen_w, image_h: screen_h };
        }
        let ratio = MAX_SIDE as f64 / longest as f64;
        Self {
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
            (sx as i32).clamp(0, self.screen_w as i32 - 1),
            (sy as i32).clamp(0, self.screen_h as i32 - 1),
        )
    }

    pub fn to_image(&self, x: i32, y: i32) -> (i32, i32) {
        let ix = x as f64 * self.image_w as f64 / self.screen_w as f64;
        let iy = y as f64 * self.image_h as f64 / self.screen_h as f64;
        (ix as i32, iy as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
