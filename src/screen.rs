use anyhow::{bail, Context, Result};
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::DynamicImage;
use std::sync::Mutex;
use xcap::Monitor;

use crate::coords::Scale;

pub struct Shot {
    pub jpeg_base64: String,
    pub scale: Scale,
    /// Which screen this is, counting from 1, and how many there are.
    pub number: usize,
    pub count: usize,
}

/// One screen's place on the desktop, in the units the mouse moves in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub w: u32,
    pub h: u32,
    pub primary: bool,
}

/// The screen the tools' x,y are on: the one last captured or last read with ui_tree.
static CURRENT: Mutex<Option<Scale>> = Mutex::new(None);

/// Every screen with its place: the main one first, the rest from left to right, top to bottom.
/// Screen numbers given to the model are positions in this list, counting from 1.
fn monitors() -> Result<Vec<(Area, Monitor)>> {
    let mut all: Vec<(Area, Monitor)> = Monitor::all()
        .context("listing monitors")?
        .into_iter()
        .filter_map(|m| {
            let area = Area {
                left: m.x().ok()?,
                top: m.y().ok()?,
                w: m.width().ok()?,
                h: m.height().ok()?,
                primary: m.is_primary().unwrap_or(false),
            };
            Some((area, m))
        })
        .collect();
    all.sort_by_key(|(a, _)| (!a.primary, a.left, a.top));
    if all.is_empty() {
        bail!("no monitor found");
    }
    Ok(all)
}

/// Which of these screens a point on the desktop is on; the nearest one when it is on none.
pub fn screen_at(areas: &[Area], point: (i32, i32)) -> usize {
    let gap = |a: &Area| {
        let beyond = |v: i32, low: i32, size: u32| (low - v).max(v - (low + size as i32 - 1)).max(0) as i64;
        beyond(point.0, a.left, a.w) + beyond(point.1, a.top, a.h)
    };
    (0..areas.len()).min_by_key(|i| gap(&areas[*i])).unwrap_or(0)
}

fn scale_of(area: &Area) -> Scale {
    Scale::for_area(area.left, area.top, area.w, area.h)
}

fn remember(scale: Scale) -> Scale {
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(scale);
    scale
}

/// The screen being worked on: the one with the window in front, or with the mouse pointer when
/// that is not known.
fn front_index(areas: &[Area]) -> usize {
    match crate::win::front_window_centre().or_else(crate::input::pointer) {
        Some(point) => screen_at(areas, point),
        None => 0,
    }
}

/// The screen with the window in front. The tools' x,y are on this screen from now on.
pub fn front_scale() -> Scale {
    let scale = match monitors() {
        Ok(all) => {
            let areas: Vec<Area> = all.iter().map(|(a, _)| *a).collect();
            scale_of(&areas[front_index(&areas)])
        }
        Err(_) => crate::win::primary_scale(),
    };
    remember(scale)
}

/// The screen the tools' x,y are on right now.
pub fn current_scale() -> Scale {
    let current = *CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    current.unwrap_or_else(front_scale)
}

/// Capture one screen: the one with this number (from 1), or the one with the window in front.
pub fn capture(number: Option<usize>) -> Result<Shot> {
    let all = monitors()?;
    let areas: Vec<Area> = all.iter().map(|(a, _)| *a).collect();
    let index = match number {
        Some(n) if n >= 1 && n <= all.len() => n - 1,
        Some(n) => bail!("there is no screen {n}; there are {} (1 to {})", all.len(), all.len()),
        None => front_index(&areas),
    };
    let (area, monitor) = &all[index];
    let rgba = monitor.capture_image().context("capturing screen")?;
    // The picture can have more pixels than the screen has mouse positions (a Retina display):
    // the size comes from the screen's place on the desktop, not from the picture.
    let scale = remember(scale_of(area));

    let mut img = DynamicImage::ImageRgba8(rgba);
    if (scale.image_w, scale.image_h) != (img.width(), img.height()) {
        img = img.resize_exact(scale.image_w, scale.image_h, FilterType::Triangle);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 80)
        .encode_image(&img.to_rgb8())
        .context("encoding jpeg")?;

    Ok(Shot {
        jpeg_base64: base64::engine::general_purpose::STANDARD.encode(jpeg),
        scale,
        number: index + 1,
        count: all.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_is_on_the_screen_that_holds_it_or_the_nearest() {
        let main = Area { left: 0, top: 0, w: 2560, h: 1440, primary: true };
        let left = Area { left: -1920, top: 0, w: 1920, h: 1080, primary: false };
        let right = Area { left: 2560, top: 200, w: 1920, h: 1080, primary: false };
        let areas = [main, left, right];
        assert_eq!(screen_at(&areas, (1280, 720)), 0);
        assert_eq!(screen_at(&areas, (-1, 500)), 1);
        assert_eq!(screen_at(&areas, (2560, 700)), 2);
        // Below the left screen, off every screen: the left one is nearest.
        assert_eq!(screen_at(&areas, (-900, 1300)), 1);
        assert_eq!(screen_at(&[], (5, 5)), 0);
    }
}
