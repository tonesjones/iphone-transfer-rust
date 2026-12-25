//! Draws icons/photoxfer.ico: a sunset photo whose three hills stand for the three copies.
//!
//! build.rs embeds the file in the .exe, so the app never draws the icon while it runs.

use eframe::egui::Color32;

/// Shapes are placed on a 64-unit grid.
const GRID: f32 = 64.0;
/// Samples per pixel, in each direction.
const SAMPLES: u32 = 4;

/// One cubic curve, whose x values only increase.
type Curve = [(f32, f32); 4];

struct Art {
    sun: (f32, f32, f32),
    hills: &'static [(Color32, [Curve; 2])],
}

const SKY_TOP: Color32 = Color32::from_rgb(255, 143, 90);
const SKY_BOTTOM: Color32 = Color32::from_rgb(255, 208, 138);
const SUN: Color32 = Color32::from_rgb(255, 246, 224);

const FULL: Art = Art {
    sun: (42.0, 21.0, 9.0),
    hills: &[
        (
            Color32::from_rgb(118, 168, 242),
            [
                [(0.0, 33.0), (9.0, 23.0), (20.0, 22.0), (31.0, 30.0)],
                [(31.0, 30.0), (42.0, 38.0), (54.0, 38.0), (64.0, 29.0)],
            ],
        ),
        (
            Color32::from_rgb(47, 104, 204),
            [
                [(0.0, 45.0), (11.0, 36.0), (23.0, 37.0), (34.0, 43.0)],
                [(34.0, 43.0), (45.0, 49.0), (55.0, 49.0), (64.0, 42.0)],
            ],
        ),
        (
            Color32::from_rgb(20, 57, 127),
            [
                [(0.0, 56.0), (13.0, 48.0), (27.0, 49.0), (39.0, 53.0)],
                [(39.0, 53.0), (51.0, 57.0), (57.0, 56.0), (64.0, 53.0)],
            ],
        ),
    ],
};

/// Two hills and a bigger sun, because three hills blur together at title bar size. The hills are
/// lighter than the band, which surrounds the icon in the title bar.
const SMALL: Art = Art {
    sun: (41.0, 21.0, 11.0),
    hills: &[
        (
            Color32::from_rgb(168, 204, 255),
            [
                [(0.0, 36.0), (10.7, 26.7), (21.3, 25.7), (32.0, 33.0)],
                [(32.0, 33.0), (42.7, 40.3), (53.3, 40.0), (64.0, 32.0)],
            ],
        ),
        (
            Color32::from_rgb(86, 145, 235),
            [
                [(0.0, 50.0), (12.0, 43.3), (23.3, 42.3), (34.0, 47.0)],
                [(34.0, 47.0), (44.7, 51.7), (54.7, 51.7), (64.0, 47.0)],
            ],
        ),
    ],
};

/// The hill's height at `x`.
fn height(curves: &[Curve; 2], x: f32) -> f32 {
    let curve = &curves[usize::from(x > curves[0][3].0)];
    let at = |t: f32, axis: fn(&(f32, f32)) -> f32| {
        let u = 1.0 - t;
        u * u * u * axis(&curve[0])
            + 3.0 * u * u * t * axis(&curve[1])
            + 3.0 * u * t * t * axis(&curve[2])
            + t * t * t * axis(&curve[3])
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..16 {
        let middle = (low + high) / 2.0;
        if at(middle, |p| p.0) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    at(low, |p| p.1)
}

fn in_tile(x: f32, y: f32, inset: f32) -> bool {
    const RADIUS: f32 = 14.0;
    let half = GRID / 2.0 - inset;
    let qx = ((x - GRID / 2.0).abs() - (half - RADIUS)).max(0.0);
    let qy = ((y - GRID / 2.0).abs() - (half - RADIUS)).max(0.0);
    qx.hypot(qy) <= RADIUS
}

/// Straight-alpha RGBA pixels, top row first.
fn draw(size: u32) -> Vec<u8> {
    let small = size <= 24;
    let (art, inset) = if small { (&SMALL, 0.0) } else { (&FULL, 1.0) };
    let side = size * SAMPLES;
    let grid = |sample: u32| (sample as f32 + 0.5) * GRID / side as f32;
    let hills: Vec<Vec<f32>> = art
        .hills
        .iter()
        .map(|(_, curves)| (0..side).map(|x| height(curves, grid(x))).collect())
        .collect();
    let color = |column: u32, y: f32| {
        let x = grid(column);
        for (heights, (color, _)) in hills.iter().zip(art.hills).rev() {
            if y >= heights[column as usize] {
                return *color;
            }
        }
        let (sun_x, sun_y, radius) = art.sun;
        if (x - sun_x).hypot(y - sun_y) <= radius {
            return SUN;
        }
        SKY_TOP.lerp_to_gamma(SKY_BOTTOM, (y / GRID / 0.65).min(1.0))
    };

    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut sum, mut inside) = ([0u32; 3], 0);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let (column, y) = (px * SAMPLES + sx, grid(py * SAMPLES + sy));
                    if in_tile(grid(column), y, inset) {
                        let [r, g, b, _] = color(column, y).to_array();
                        for (total, part) in sum.iter_mut().zip([r, g, b]) {
                            *total += u32::from(part);
                        }
                        inside += 1;
                    }
                }
            }
            rgba.extend(sum.map(|total| (total / inside.max(1)) as u8));
            rgba.push((inside * 255 / (SAMPLES * SAMPLES)) as u8);
        }
    }
    rgba
}

/// The icon as a Windows .ico with the sizes Explorer and the taskbar pick from.
fn ico() -> Vec<u8> {
    const SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];
    let images: Vec<Vec<u8>> = SIZES.iter().map(|&size| bitmap(size)).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * SIZES.len() as u32;
    for (size, image) in SIZES.iter().zip(&images) {
        // A dimension byte of 0 means 256.
        let side = (*size % 256) as u8;
        out.extend_from_slice(&[side, side, 0, 0, 1, 0, 32, 0]);
        out.extend_from_slice(&(image.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += image.len() as u32;
    }
    for image in images {
        out.extend_from_slice(&image);
    }
    out
}

/// A 32-bit bottom-up BGRA bitmap with an empty AND mask, as .ico entries store it.
fn bitmap(size: u32) -> Vec<u8> {
    let rgba = draw(size);
    let mask_row = size.div_ceil(32) * 4;
    let mut out = Vec::new();
    for value in [40, size, size * 2] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for row in rgba.chunks_exact(size as usize * 4).rev() {
        for &[r, g, b, a] in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    out.resize(out.len() + (mask_row * size) as usize, 0);
    out
}

/// Set PHOTOXFER_WRITE_ICON=1 to regenerate the file after changing the drawing.
#[test]
fn checked_in_ico_matches_drawing() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/icons/photoxfer.ico");
    let expected = ico();
    if std::env::var_os("PHOTOXFER_WRITE_ICON").is_some() {
        std::fs::write(path, &expected).unwrap();
    }
    assert!(std::fs::read(path).unwrap() == expected, "{path} is stale");
}
