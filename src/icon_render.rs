// Application icon, drawn procedurally. Shared by build.rs (the .ico embedded
// in the exe) and the app itself (the window icon).

/// Renders the icon as straight-alpha RGBA, `size` × `size`.
#[allow(dead_code)]
pub fn render_icon(size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) / size as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) / size as f32;
                    let c = icon_shade(x, y);
                    for i in 0..4 {
                        acc[i] += c[i];
                    }
                }
            }
            let n = (SS * SS) as f32;
            let a = acc[3] / n;
            if a <= 0.0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                for i in 0..3 {
                    out.push(((acc[i] / n / a).clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
                }
                out.push((a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
        }
    }
    out
}

fn icon_rrect(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> bool {
    let dx = (x - cx).abs() - (hw - r);
    let dy = (y - cy).abs() - (hh - r);
    let (ox, oy) = (dx.max(0.0), dy.max(0.0));
    (ox * ox + oy * oy).sqrt() + dx.max(dy).min(0.0) - r <= 0.0
}

/// Premultiplied colour of the icon at (x, y) in 0..1.
fn icon_shade(x: f32, y: f32) -> [f32; 4] {
    fn over(dst: [f32; 4], rgb: [u8; 3], a: f32) -> [f32; 4] {
        let s = [rgb[0] as f32 / 255.0 * a, rgb[1] as f32 / 255.0 * a, rgb[2] as f32 / 255.0 * a, a];
        [s[0] + dst[0] * (1.0 - a), s[1] + dst[1] * (1.0 - a), s[2] + dst[2] * (1.0 - a), s[3] + dst[3] * (1.0 - a)]
    }
    let mut c = [0f32; 4];
    if icon_rrect(x, y, 0.5, 0.5, 0.47, 0.47, 0.21) {
        c = over(c, [0x17, 0x1B, 0x24], 1.0);
    } else {
        return c;
    }
    // Frame A (back) and frame B (front, translucent): two overlapping videos.
    if icon_rrect(x, y, 0.40, 0.39, 0.27, 0.19, 0.06) {
        c = over(c, [0x4C, 0x9B, 0xFF], 1.0);
    }
    if icon_rrect(x, y, 0.60, 0.61, 0.27, 0.19, 0.06) {
        c = over(c, [0xFF, 0x9F, 0x43], 0.86);
    }
    // Play triangle on frame B.
    let (tx, ty, s) = (0.605, 0.61, 0.095);
    let inside = x >= tx - s * 0.75 && (y - ty).abs() <= (tx + s - x) * 0.62 && x <= tx + s;
    if inside {
        c = over(c, [0xFF, 0xFF, 0xFF], 1.0);
    }
    c
}
