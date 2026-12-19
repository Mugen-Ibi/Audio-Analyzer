//! One-shot CPU rendering for headless exports. Use egui's own layout and
//! tessellation, including its antialiasing geometry, at one pixel per point.
//! The normal interactive renderer remains GPU-backed.
use super::{Studio, style};
use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect,
    epaint::{Primitive, Vertex},
    pos2, vec2,
};
use std::sync::Arc;

pub(super) fn render(app: &mut Studio, [w, h]: [usize; 2]) -> Result<ColorImage, String> {
    let ctx = egui::Context::default();
    style::setup(&ctx);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32))),
        time: Some(0.0),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| app.render(ui));
    let updates = std::mem::take(&mut out.textures_delta.set);
    out.textures_delta.clear();
    let mut textures = std::collections::HashMap::new();
    for (id, changes) in updates {
        for change in changes {
            let egui::ImageData::Color(data) = change.image;
            if let Some([x, y]) = change.pos {
                let atlas = textures.get_mut(&id).ok_or("missing texture atlas")?;
                let image: &mut ColorImage = Arc::make_mut(atlas);
                for row in 0..data.height() {
                    let start = (y + row) * image.width() + x;
                    let width = data.width();
                    image.pixels_mut()[start..start + width]
                        .copy_from_slice(&data.pixels()[row * width..(row + 1) * width]);
                }
            } else {
                textures.insert(id, data);
            }
        }
    }
    let mut image = ColorImage::filled([w, h], style::BG);
    for command in ctx.tessellate(out.shapes, out.pixels_per_point) {
        let Primitive::Mesh(mesh) = command.primitive else {
            return Err("custom paint callbacks cannot be exported".into());
        };
        let texture = textures.get(&mesh.texture_id).ok_or("missing texture")?;
        for tri in mesh.indices.as_chunks::<3>().0 {
            let vertices = tri.map(|index| mesh.vertices[index as usize]);
            triangle(&mut image, command.clip_rect, texture, vertices);
        }
    }
    Ok(image)
}

/// Fixed-point edge tests give adjoining triangles consistent coverage.
/// Top and left edges own pixels whose centers land exactly on a seam.
fn triangle(dst: &mut ColorImage, clip: Rect, tex: &ColorImage, mut v: [Vertex; 3]) {
    let bounds = Rect::from_points(&v.map(|v| v.pos)).intersect(clip);
    let mut p = v.map(|v| {
        (
            (v.pos.x * 256.).round() as i64,
            (v.pos.y * 256.).round() as i64,
        )
    });
    let edge = |a: (i64, i64), b: (i64, i64), q: (i64, i64)| {
        (b.0 - a.0) * (q.1 - a.1) - (b.1 - a.1) * (q.0 - a.0)
    };
    let area = edge(p[0], p[1], p[2]);
    if area == 0 {
        return;
    }
    if area < 0 {
        p.swap(1, 2);
        v.swap(1, 2);
    }
    let inv = 1.0 / area.abs() as f32;
    let edges = [(p[1], p[2]), (p[2], p[0]), (p[0], p[1])];
    let inclusive = edges.map(|(a, b)| b.1 < a.1 || (b.1 == a.1 && b.0 > a.0));
    let uniform = v[0].color == v[1].color && v[1].color == v[2].color;
    let solid = v.iter().all(|v| v.uv == egui::epaint::WHITE_UV);
    let end_x = (bounds.max.x.ceil() as usize).min(dst.width());
    let end_y = (bounds.max.y.ceil() as usize).min(dst.height());
    for y in bounds.min.y as usize..end_y {
        for x in bounds.min.x as usize..end_x {
            let q = (x as i64 * 256 + 128, y as i64 * 256 + 128);
            let d = edges.map(|(a, b)| edge(a, b, q));
            if (0..3).any(|i| d[i] < 0 || (d[i] == 0 && !inclusive[i])) {
                continue;
            }
            let weight = d.map(|w| w as f32 * inv);
            let mut color = v[0].color;
            if !uniform {
                let channel = |i: usize| {
                    (v[0].color[i] as f32 * weight[0]
                        + v[1].color[i] as f32 * weight[1]
                        + v[2].color[i] as f32 * weight[2])
                        .round() as u8
                };
                color = Color32::from_rgba_premultiplied(
                    channel(0),
                    channel(1),
                    channel(2),
                    channel(3),
                );
            }
            if !solid {
                let uv = v[0].uv.to_vec2() * weight[0]
                    + v[1].uv.to_vec2() * weight[1]
                    + v[2].uv.to_vec2() * weight[2];
                color = color * bilinear(tex, uv.to_pos2());
            }
            dst[(x, y)] = dst[(x, y)].blend(color);
        }
    }
}

fn bilinear(tex: &ColorImage, uv: Pos2) -> Color32 {
    let max_x = tex.width() - 1;
    let max_y = tex.height() - 1;
    let p = pos2(
        (uv.x * tex.width() as f32 - 0.5).clamp(0., max_x as f32),
        (uv.y * tex.height() as f32 - 0.5).clamp(0., max_y as f32),
    );
    let x = p.x as usize;
    let y = p.y as usize;
    let row = |r| tex[(x, r)].lerp_to_gamma(tex[((x + 1).min(max_x), r)], p.x.fract());
    row(y).lerp_to_gamma(row((y + 1).min(max_y)), p.y.fract())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adjacent_triangles_cover_each_pixel_once_in_either_winding() {
        let mut dst = ColorImage::filled([5, 5], Color32::BLACK);
        let tex = ColorImage::filled([1, 1], Color32::WHITE);
        let color = Color32::from_white_alpha(128);
        let v = |x, y| Vertex {
            pos: pos2(x, y),
            uv: egui::epaint::WHITE_UV,
            color,
        };
        let clip = Rect::from_min_max(pos2(1., 1.), pos2(4., 4.));
        triangle(&mut dst, clip, &tex, [v(0., 0.), v(5., 0.), v(5., 5.)]);
        triangle(&mut dst, clip, &tex, [v(0., 0.), v(0., 5.), v(5., 5.)]);
        for y in 0..5 {
            for x in 0..5 {
                let inside = (1..4).contains(&x) && (1..4).contains(&y);
                assert_eq!(
                    dst[(x, y)],
                    if inside {
                        Color32::BLACK.blend(color)
                    } else {
                        Color32::BLACK
                    }
                );
            }
        }
    }
}
