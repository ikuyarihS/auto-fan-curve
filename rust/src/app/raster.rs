//! Draws egui's triangles into one bitmap on the CPU. No GPU context: a graphics driver alone would take more memory in
//! this process than the whole window does.

use egui::epaint::{ClippedPrimitive, ImageData, ImageDelta, Primitive, Vertex};
use egui::{Color32, Rect, TextureId, TexturesDelta};
use std::collections::HashMap;

struct Tex {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}
#[derive(Default)]
pub struct Raster {
    tex: HashMap<TextureId, Tex>,
}
/// src over dst, src with premultiplied alpha
#[inline(always)]
fn blend(d: u32, s: [u32; 4]) -> u32 {
    let k = 255 - s[3];
    let m = |sh: u32, c: u32| (c + (((d >> sh & 255) * k + 127) / 255)).min(255) << sh;
    m(16, s[0]) | m(8, s[1]) | m(0, s[2])
}
impl Raster {
    pub fn textures(&mut self, d: &TexturesDelta) {
        for (id, list) in &d.set {
            for i in list {
                self.set(*id, i);
            }
        }
        for id in &d.free {
            self.tex.remove(id);
        }
    }
    fn set(&mut self, id: TextureId, d: &ImageDelta) {
        let ImageData::Color(img) = &d.image;
        let [w, h] = img.resolution();
        match (d.pos, self.tex.get_mut(&id)) {
            (Some([x, y]), Some(t)) => {
                for r in 0..h.min(t.h.saturating_sub(y)) {
                    let n = w.min(t.w.saturating_sub(x));
                    t.px[(y + r) * t.w + x..][..n].copy_from_slice(&img.pixels()[r * w..][..n]);
                }
            }
            _ => {
                self.tex.insert(id, Tex { w, h, px: img.pixels().to_vec() });
            }
        }
    }
    /// `buf`: w x h pixels 0x00RRGGBB
    pub fn draw(&self, buf: &mut [u32], w: usize, h: usize, ppp: f32, prims: &[ClippedPrimitive]) {
        for p in prims {
            let Primitive::Mesh(m) = &p.primitive else { continue };
            let Some(t) = self.tex.get(&m.texture_id) else { continue };
            let c = clip(p.clip_rect, ppp, w, h);
            if c.0 >= c.2 || c.1 >= c.3 {
                continue;
            }
            for i in m.indices.chunks_exact(3) {
                let v = [&m.vertices[i[0] as usize], &m.vertices[i[1] as usize], &m.vertices[i[2] as usize]];
                triangle(buf, w, c, ppp, t, v);
            }
        }
    }
}
fn clip(r: Rect, ppp: f32, w: usize, h: usize) -> (i32, i32, i32, i32) {
    let q = |v: f32, m: usize| (v * ppp).round().clamp(0.0, m as f32) as i32;
    (q(r.min.x, w), q(r.min.y, h), q(r.max.x, w), q(r.max.y, h))
}
fn triangle(buf: &mut [u32], w: usize, c: (i32, i32, i32, i32), ppp: f32, t: &Tex, v: [&Vertex; 3]) {
    let mut p = [0, 1, 2].map(|i| (v[i].pos.x * ppp, v[i].pos.y * ppp));
    let mut v = v;
    let mut area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    if area == 0.0 || !area.is_finite() {
        return;
    }
    if area < 0.0 {
        p.swap(1, 2);
        v.swap(1, 2);
        area = -area;
    }
    let ymin = p.iter().map(|q| q.1).fold(f32::MAX, f32::min);
    let ymax = p.iter().map(|q| q.1).fold(f32::MIN, f32::max);
    // rows and columns whose centre is inside; a centre on a shared edge belongs to one side only
    let y0 = ((ymin - 0.5).ceil() as i32).max(c.1);
    let y1 = ((ymax - 0.5).ceil() as i32).min(c.3);
    let flat = v[0].color == v[1].color && v[0].color == v[2].color;
    let same_uv = v[0].uv == v[1].uv && v[0].uv == v[2].uv;
    let texel = |u: f32, k: f32| {
        let x = ((u * t.w as f32) as usize).min(t.w - 1);
        let y = ((k * t.h as f32) as usize).min(t.h - 1);
        t.px[y * t.w + x]
    };
    let solid = if flat && same_uv {
        let (a, b) = (v[0].color.to_array(), texel(v[0].uv.x, v[0].uv.y).to_array());
        Some([0, 1, 2, 3].map(|i| (a[i] as u32 * b[i] as u32 + 127) / 255))
    } else {
        None
    };
    if solid == Some([0; 4]) {
        return;
    }
    for y in y0..y1 {
        let fy = y as f32 + 0.5;
        let (mut l, mut r) = (f32::MIN, f32::MAX);
        for i in 0..3 {
            let (a, b) = (p[i], p[(i + 1) % 3]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            if dy == 0.0 {
                continue;
            }
            // clockwise on screen: the inside is left of an edge going down
            let x = a.0 + dx * (fy - a.1) / dy;
            if dy > 0.0 {
                r = r.min(x);
            } else {
                l = l.max(x);
            }
        }
        let x0 = ((l - 0.5).ceil().max(c.0 as f32)) as i32;
        let x1 = ((r - 0.5).ceil().min(c.2 as f32)) as i32;
        if x0 >= x1 {
            continue;
        }
        let row = &mut buf[y as usize * w + x0 as usize..y as usize * w + x1 as usize];
        if let Some(s) = solid {
            if s[3] == 255 {
                row.fill(s[0] << 16 | s[1] << 8 | s[2]);
            } else {
                for d in row {
                    *d = blend(*d, s);
                }
            }
            continue;
        }
        // the weights change by the same step from pixel to pixel
        let wt = |x: f32| {
            let e = |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0) * (fy - a.1) - (b.1 - a.1) * (x - a.0)) / area;
            [e(p[1], p[2]), e(p[2], p[0]), e(p[0], p[1])]
        };
        let (mut k, s) = (wt(x0 as f32 + 0.5), {
            let (a, b) = (wt(0.0), wt(1.0));
            [b[0] - a[0], b[1] - a[1], b[2] - a[2]]
        });
        let col = [0, 1, 2].map(|i| v[i].color.to_array());
        let white = if same_uv { Some(texel(v[0].uv.x, v[0].uv.y).to_array()) } else { None };
        for d in row {
            let tx = white.unwrap_or_else(|| texel(k[0] * v[0].uv.x + k[1] * v[1].uv.x + k[2] * v[2].uv.x, k[0] * v[0].uv.y + k[1] * v[1].uv.y + k[2] * v[2].uv.y).to_array());
            if tx[3] != 0 {
                let s = if flat {
                    [0, 1, 2, 3].map(|i| (col[0][i] as u32 * tx[i] as u32 + 127) / 255)
                } else {
                    [0, 1, 2, 3].map(|i| {
                        let c = (k[0] * col[0][i] as f32 + k[1] * col[1][i] as f32 + k[2] * col[2][i] as f32).clamp(0.0, 255.0);
                        (c * tx[i] as f32 / 255.0 + 0.5) as u32
                    })
                };
                *d = blend(*d, s);
            }
            for i in 0..3 {
                k[i] += s[i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Mesh};
    #[test]
    fn a_square_covers_each_pixel_once() {
        let mut r = Raster::default();
        let id = TextureId::default();
        r.tex.insert(id, Tex { w: 1, h: 1, px: vec![Color32::WHITE] });
        let mut m = Mesh::default();
        // half transparent: a pixel drawn twice would be brighter
        m.add_colored_rect(Rect::from_min_max(pos2(1.0, 1.0), pos2(7.0, 5.0)), Color32::from_rgba_premultiplied(100, 0, 0, 128));
        let mut b = vec![0u32; 80];
        r.draw(&mut b, 10, 8, 1.0, &[ClippedPrimitive { clip_rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(6.0, 8.0)), primitive: Primitive::Mesh(m) }]);
        for y in 0..8 {
            for x in 0..10 {
                let want = if (1..6).contains(&x) && (1..5).contains(&y) { 100 << 16 } else { 0 };
                assert_eq!(b[y * 10 + x], want, "{x},{y}");
            }
        }
    }
}
