//! The kiss mark that follows the mouse pointer, so it is easy to see where KissDive is pointing.
//! Only the outline lives here; each platform paints it its own way.

/// Points along each edge of a lip.
const EDGE_POINTS: usize = 28;
/// The mark leans a little, the way a kiss left on paper does. In radians, anticlockwise on screen.
const LEAN: f32 = 0.21;
/// How far the mark's box starts from the pointer's tip, right and down, as a share of its size:
/// the tip itself stays uncovered, so what is being clicked can still be seen.
pub const OFFSET: (f32, f32) = (0.04, 0.02);

/// The upper and the lower lip as closed outlines, inside a square `size` wide with its top left
/// corner at the origin and y growing downwards.
pub fn lips(size: f32) -> [Vec<(f32, f32)>; 2] {
    let xs = |half: f32| (0..=EDGE_POINTS).map(move |i| -half + 2.0 * half * i as f32 / EDGE_POINTS as f32);
    let round = |x: f32, half: f32| (1.0 - (x / half).powi(2)).max(0.0);
    // The top edge of the upper lip, with the two peaks and the dip between them.
    let top = |x: f32| {
        let peaks = 0.17 * (-((x.abs() - 0.34) / 0.21).powi(2)).exp();
        let dip = 0.11 * (-(x / 0.14).powi(2)).exp();
        -(0.40 * round(x, 1.0).powf(0.6) + peaks - dip)
    };
    // The lips do not quite touch: the gap between them is what makes it read as a mouth.
    let gap = |x: f32, half: f32| 0.045 * round(x, half).sqrt();
    let bottom = |x: f32| 0.56 * round(x, 0.9).powf(0.7);

    let upper: Vec<(f32, f32)> =
        xs(1.0).map(|x| (x, top(x))).chain(xs(1.0).rev().map(|x| (x, -gap(x, 1.0)))).collect();
    let lower: Vec<(f32, f32)> =
        xs(0.9).map(|x| (x, gap(x, 0.9))).chain(xs(0.9).rev().map(|x| (x, bottom(x)))).collect();

    let (sin, cos) = LEAN.sin_cos();
    let place = |points: Vec<(f32, f32)>| {
        points
            .into_iter()
            .map(|(x, y)| {
                let (x, y) = (x * cos + y * sin, y * cos - x * sin);
                (size * (0.5 + x * 0.43), size * (0.5 + y * 0.43))
            })
            .collect()
    };
    [place(upper), place(lower)]
}

/// True when the point is inside the closed outline.
fn inside(outline: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut odd = false;
    for (i, a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            odd = !odd;
        }
    }
    odd
}

/// How far the point is from the outline's nearest edge.
fn distance(outline: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let mut nearest = f32::MAX;
    for (i, a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let along = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
        nearest = nearest.min(((x - a.0 - dx * along).powi(2) + (y - a.1 - dy * along).powi(2)).sqrt());
    }
    nearest
}

/// The kiss mark as a square picture with a clear background: the program's icon.
pub fn picture(size: u32) -> image::RgbaImage {
    const RED: [f32; 3] = [226.0, 28.0, 72.0];
    const PALE: [f32; 3] = [255.0, 236.0, 240.0];
    let lips = lips(size as f32);
    let edge = size as f32 * 0.035;
    // Each dot is looked at in several places, so the outline comes out smooth.
    let fine = if size >= 512 { 2 } else { 4 };
    image::RgbaImage::from_fn(size, size, |px, py| {
        let (mut red, mut pale) = (0u32, 0u32);
        for i in 0..fine * fine {
            let x = px as f32 + ((i % fine) as f32 + 0.5) / fine as f32;
            let y = py as f32 + ((i / fine) as f32 + 0.5) / fine as f32;
            if lips.iter().any(|lip| inside(lip, x, y)) {
                red += 1;
            } else if lips.iter().any(|lip| distance(lip, x, y) < edge) {
                pale += 1;
            }
        }
        let covered = red + pale;
        if covered == 0 {
            return image::Rgba([0, 0, 0, 0]);
        }
        let mix = |i: usize| ((RED[i] * red as f32 + PALE[i] * pale as f32) / covered as f32).round() as u8;
        image::Rgba([mix(0), mix(1), mix(2), (covered * 255 / (fine * fine)) as u8])
    })
}

/// Write the icon files that are kept in `assets`: `icon.ico` for Windows, `icon.icns` for the Mac
/// and `icon.png` for the README. Run again whenever the mark changes.
pub fn write_icons(dir: &std::path::Path) -> anyhow::Result<()> {
    use std::io::Write;
    let png = |size: u32| -> anyhow::Result<Vec<u8>> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        picture(size).write_to(&mut bytes, image::ImageFormat::Png)?;
        Ok(bytes.into_inner())
    };
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("icon.png"), png(256)?)?;

    // An .icns is a list of pictures, each under a four-letter name that says its size.
    let mut body = Vec::new();
    for (name, size) in [(b"ic07", 128u32), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)] {
        let picture = png(size)?;
        body.write_all(name)?;
        body.write_all(&(picture.len() as u32 + 8).to_be_bytes())?;
        body.write_all(&picture)?;
    }
    let mut icns = b"icns".to_vec();
    icns.write_all(&(body.len() as u32 + 8).to_be_bytes())?;
    icns.write_all(&body)?;
    std::fs::write(dir.join("icon.icns"), icns)?;

    // An .ico is a short list of sizes followed by one picture for each.
    let sizes = [16u32, 24, 32, 48, 64, 256];
    let pictures = sizes.iter().map(|size| png(*size)).collect::<anyhow::Result<Vec<_>>>()?;
    let mut ico = Vec::new();
    ico.write_all(&[0, 0, 1, 0])?;
    ico.write_all(&(sizes.len() as u16).to_le_bytes())?;
    let mut at = 6 + 16 * sizes.len() as u32;
    for (size, picture) in sizes.iter().zip(&pictures) {
        // 256 is written as 0.
        ico.write_all(&[*size as u8, *size as u8, 0, 0, 1, 0, 32, 0])?;
        ico.write_all(&(picture.len() as u32).to_le_bytes())?;
        ico.write_all(&at.to_le_bytes())?;
        at += picture.len() as u32;
    }
    for picture in &pictures {
        ico.write_all(picture)?;
    }
    std::fs::write(dir.join("icon.ico"), ico)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_stays_inside_its_square() {
        for lip in lips(60.0) {
            assert!(lip.len() > 20);
            assert!(lip.iter().all(|(x, y)| (0.0..=60.0).contains(x) && (0.0..=60.0).contains(y)), "{lip:?}");
        }
    }

    #[test]
    fn the_upper_lip_is_above_the_lower_one_with_a_gap_between() {
        let [upper, lower] = lips(100.0);
        let lowest_of_upper = upper.iter().filter(|(x, _)| (*x - 50.0).abs() < 4.0).map(|p| p.1).fold(f32::MIN, f32::max);
        let highest_of_lower = lower.iter().filter(|(x, _)| (*x - 50.0).abs() < 4.0).map(|p| p.1).fold(f32::MAX, f32::min);
        assert!(lowest_of_upper < highest_of_lower, "{lowest_of_upper} {highest_of_lower}");
    }

    #[test]
    fn the_picture_is_red_on_the_lips_and_clear_in_the_corners() {
        let picture = picture(64);
        assert_eq!(picture.get_pixel(0, 0).0[3], 0);
        assert_eq!(picture.get_pixel(63, 63).0[3], 0);
        // Well inside the lower lip.
        let lip = picture.get_pixel(32, 42).0;
        assert_eq!(lip[3], 255);
        assert!(lip[0] > 200 && lip[1] < 80, "{lip:?}");
    }

    #[test]
    fn it_is_wider_than_it_is_tall() {
        let all: Vec<(f32, f32)> = lips(100.0).concat();
        let span = |pick: fn(&(f32, f32)) -> f32| {
            all.iter().map(pick).fold(f32::MIN, f32::max) - all.iter().map(pick).fold(f32::MAX, f32::min)
        };
        assert!(span(|p| p.0) > span(|p| p.1) * 1.3);
    }
}
