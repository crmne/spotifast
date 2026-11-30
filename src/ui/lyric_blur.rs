//! The picture of a text's light: its glyphs put together from the font
//! texture and blurred.

/// A glyph's rectangle in the font texture, and where it sits in its text, in
/// pixels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stamp {
    pub at: (i32, i32),
    pub from: (usize, usize),
    pub size: (usize, usize),
}

/// How strongly each pixel is lit, and where the top left one sits in the
/// text.
#[derive(Debug)]
pub(super) struct Light {
    pub corner: (i32, i32),
    pub width: usize,
    pub height: usize,
    pub alpha: Vec<u8>,
}

/// The width of each side of the boxes that, run three times, blur about as a
/// Gaussian of `sigma` pixels does.
fn radius_for(sigma: f32) -> usize {
    ((((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as usize).max(1)
}

/// Replaces each value of `line` by the mean of the ones within `radius` of
/// it, taking what is past the ends as dark.
fn box_blur(line: &mut [f32], radius: usize, scratch: &mut Vec<f32>) {
    scratch.clear();
    scratch.extend_from_slice(line);
    let span = (2 * radius + 1) as f32;
    let mut sum: f32 = scratch.iter().take(radius).sum();
    for (index, value) in line.iter_mut().enumerate() {
        sum += scratch.get(index + radius).copied().unwrap_or(0.0);
        *value = sum / span;
        if index >= radius {
            sum -= scratch[index - radius];
        }
    }
}

/// The light around the glyphs of `stamps`, spread by `sigma` pixels.
/// `coverage` says how much of a pixel of the font texture its glyph covers.
/// `None` when there is nothing to light.
pub(super) fn light(
    stamps: &[Stamp],
    coverage: impl Fn(usize, usize) -> u8,
    sigma: f32,
) -> Option<Light> {
    let radius = radius_for(sigma);
    // Room for three passes to spread into.
    let margin = (3 * radius + 1) as i32;
    let left = stamps.iter().map(|stamp| stamp.at.0).min()? - margin;
    let top = stamps.iter().map(|stamp| stamp.at.1).min()? - margin;
    let right = stamps
        .iter()
        .map(|stamp| stamp.at.0 + stamp.size.0 as i32)
        .max()?
        + margin;
    let bottom = stamps
        .iter()
        .map(|stamp| stamp.at.1 + stamp.size.1 as i32)
        .max()?
        + margin;
    let (width, height) = ((right - left) as usize, (bottom - top) as usize);
    let mut values = vec![0.0f32; width * height];
    for stamp in stamps {
        let (x, y) = ((stamp.at.0 - left) as usize, (stamp.at.1 - top) as usize);
        for row in 0..stamp.size.1 {
            for column in 0..stamp.size.0 {
                let covered =
                    f32::from(coverage(stamp.from.0 + column, stamp.from.1 + row)) / 255.0;
                let value = &mut values[(y + row) * width + x + column];
                *value = value.max(covered);
            }
        }
    }
    let mut scratch = Vec::new();
    let mut column = vec![0.0f32; height];
    for _ in 0..3 {
        for row in values.chunks_mut(width) {
            box_blur(row, radius, &mut scratch);
        }
        for x in 0..width {
            for (y, value) in column.iter_mut().enumerate() {
                *value = values[y * width + x];
            }
            box_blur(&mut column, radius, &mut scratch);
            for (y, value) in column.iter().enumerate() {
                values[y * width + x] = *value;
            }
        }
    }
    Some(Light {
        corner: (left, top),
        width,
        height,
        alpha: values
            .into_iter()
            .map(|value| (value * 255.0).round().clamp(0.0, 255.0) as u8)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wider_spread_takes_wider_boxes() {
        assert_eq!(radius_for(0.1), 1);
        assert_eq!(radius_for(2.0), 2);
        assert_eq!(radius_for(8.0), 8);
    }

    #[test]
    fn a_glyph_s_light_spreads_evenly_around_it_and_fades_out() {
        let stamp = Stamp {
            at: (10, 20),
            from: (5, 7),
            size: (8, 8),
        };
        let covered = |x: usize, y: usize| {
            assert!((5..13).contains(&x) && (7..15).contains(&y));
            255
        };
        let light = light(&[stamp], covered, 2.0).unwrap();
        // Radius 2 leaves seven pixels of room on every side.
        assert_eq!(light.corner, (3, 13));
        assert_eq!((light.width, light.height), (22, 22));
        let at = |x: usize, y: usize| light.alpha[y * light.width + x];
        assert!(at(11, 11) > at(7, 11));
        assert!(at(7, 11) > at(3, 11));
        assert!(at(3, 11) > 0);
        assert_eq!(at(0, 11), 0);
        for (x, y) in [(3, 11), (5, 9)] {
            assert_eq!(at(x, y), at(21 - x, y));
            assert_eq!(at(x, y), at(y, x));
        }
        // The light is moved about, not made or lost.
        let total: u32 = light.alpha.iter().map(|value| u32::from(*value)).sum();
        assert!(total.abs_diff(64 * 255) < 300, "{total}");
    }

    #[test]
    fn nothing_makes_no_light() {
        assert!(light(&[], |_, _| 255, 2.0).is_none());
    }
}
