//! The Vic application icon, generated at build time so the repo stays
//! asset-free. Drawn with a small supersampled vector routine.

use egui::IconData;

const SIZE: u32 = 128;
const SS: u32 = 4;

pub fn app_icon() -> IconData {
    let hi_size = SIZE * SS;
    let mut hi = vec![0u8; (hi_size * hi_size * 4) as usize];

    let scale = SS as f32;

    // Rounded dark tile with a hairline edge.
    fill_rounded_rect(
        &mut hi,
        hi_size,
        [0.0, 0.0],
        [SIZE as f32, SIZE as f32],
        31.0,
        0.0,
        [38, 43, 53, 255],
    );
    fill_rounded_rect(
        &mut hi,
        hi_size,
        [1.1, 1.1],
        [SIZE as f32 - 2.2, SIZE as f32 - 2.2],
        30.0,
        4.0,
        [16, 19, 25, 255],
    );

    // A subtle warm glow behind the mark.
    fill_ellipse(
        &mut hi,
        hi_size,
        [74.0, 69.0],
        [43.0, 38.0],
        [88, 32, 39, 46],
    );

    // The V mark: a light left stroke and a Victory-red right stroke.
    draw_line(
        &mut hi,
        hi_size,
        [39.0, 34.0],
        [64.0, 94.0],
        13.0,
        [238, 241, 247, 255],
    );
    draw_line(
        &mut hi,
        hi_size,
        [64.0, 94.0],
        [94.0, 30.0],
        13.0,
        [242, 85, 95, 255],
    );

    // A tiny highlight at the apex gives the mark a bit of dimension.
    draw_line(
        &mut hi,
        hi_size,
        [64.5, 91.0],
        [91.5, 34.5],
        2.2,
        [255, 159, 166, 210],
    );

    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut acc = [0u32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x * SS + sx;
                    let py = y * SS + sy;
                    let i = ((py * hi_size + px) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += hi[i + c] as u32;
                    }
                }
            }
            let out = ((y * SIZE + x) * 4) as usize;
            let samples = (SS * SS) as u32;
            for c in 0..4 {
                rgba[out + c] = (acc[c] / samples) as u8;
            }
        }
    }

    let _ = scale;
    IconData {
        rgba,
        width: SIZE,
        height: SIZE,
    }
}

fn fill_rounded_rect(
    buf: &mut [u8],
    size: u32,
    min: [f32; 2],
    size_xy: [f32; 2],
    radius: f32,
    inset: f32,
    color: [u8; 4],
) {
    let x0 = min[0] + inset;
    let y0 = min[1] + inset;
    let x1 = min[0] + size_xy[0] - inset;
    let y1 = min[1] + size_xy[1] - inset;
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hw = (x1 - x0) * 0.5;
    let hh = (y1 - y0) * 0.5;

    for y in 0..size {
        for x in 0..size {
            let px = (x as f32 + 0.5) / SS as f32;
            let py = (y as f32 + 0.5) / SS as f32;
            let d = rounded_box_sdf(px, py, cx, cy, hw, hh, radius);
            let alpha = (0.5 - d).clamp(0.0, 1.0);
            if alpha > 0.0 {
                blend(
                    buf,
                    size,
                    x,
                    y,
                    [
                        color[0],
                        color[1],
                        color[2],
                        (color[3] as f32 * alpha) as u8,
                    ],
                );
            }
        }
    }
}

fn fill_ellipse(buf: &mut [u8], size: u32, center: [f32; 2], radii: [f32; 2], color: [u8; 4]) {
    for y in 0..size {
        for x in 0..size {
            let px = (x as f32 + 0.5) / SS as f32;
            let py = (y as f32 + 0.5) / SS as f32;
            let dx = (px - center[0]) / radii[0];
            let dy = (py - center[1]) / radii[1];
            let d = (dx * dx + dy * dy).sqrt();
            let alpha = ((1.0 - d) * 40.0).clamp(0.0, 1.0) * (color[3] as f32 / 255.0);
            if alpha > 0.0 {
                blend(
                    buf,
                    size,
                    x,
                    y,
                    [color[0], color[1], color[2], (alpha * 255.0) as u8],
                );
            }
        }
    }
}

fn draw_line(buf: &mut [u8], size: u32, a: [f32; 2], b: [f32; 2], thickness: f32, color: [u8; 4]) {
    let min_x = (a[0].min(b[0]) - thickness).floor().max(0.0) as u32 * SS;
    let max_x = ((a[0].max(b[0]) + thickness).ceil() as u32 * SS).min(size);
    let min_y = (a[1].min(b[1]) - thickness).floor().max(0.0) as u32 * SS;
    let max_y = ((a[1].max(b[1]) + thickness).ceil() as u32 * SS).min(size);

    for y in min_y..max_y {
        for x in min_x..max_x {
            let px = (x as f32 + 0.5) / SS as f32;
            let py = (y as f32 + 0.5) / SS as f32;
            let d = point_segment_distance([px, py], a, b);
            let alpha = (thickness * 0.5 + 0.7 - d).clamp(0.0, 1.0);
            if alpha > 0.0 {
                blend(
                    buf,
                    size,
                    x,
                    y,
                    [
                        color[0],
                        color[1],
                        color[2],
                        (color[3] as f32 * alpha) as u8,
                    ],
                );
            }
        }
    }
}

fn rounded_box_sdf(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn point_segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let apx = p[0] - a[0];
    let apy = p[1] - a[1];
    let len2 = abx * abx + aby * aby;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        ((apx * abx + apy * aby) / len2).clamp(0.0, 1.0)
    };
    let dx = apx - abx * t;
    let dy = apy - aby * t;
    (dx * dx + dy * dy).sqrt()
}

fn blend(buf: &mut [u8], size: u32, x: u32, y: u32, color: [u8; 4]) {
    if x >= size || y >= size {
        return;
    }
    let i = ((y * size + x) * 4) as usize;
    let sa = color[3] as f32 / 255.0;
    let da = buf[i + 3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        return;
    }
    for c in 0..3 {
        let src = color[c] as f32;
        let dst = buf[i + c] as f32;
        buf[i + c] = ((src * sa + dst * da * (1.0 - sa)) / out_a).round() as u8;
    }
    buf[i + 3] = (out_a * 255.0).round() as u8;
}
