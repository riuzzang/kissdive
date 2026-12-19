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
    fn it_is_wider_than_it_is_tall() {
        let all: Vec<(f32, f32)> = lips(100.0).concat();
        let span = |pick: fn(&(f32, f32)) -> f32| {
            all.iter().map(pick).fold(f32::MIN, f32::max) - all.iter().map(pick).fold(f32::MAX, f32::min)
        };
        assert!(span(|p| p.0) > span(|p| p.1) * 1.3);
    }
}
