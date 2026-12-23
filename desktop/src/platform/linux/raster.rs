//! Draws the triangles of egui into memory. The chat box is small and changes rarely, so it needs no graphics driver.
use eframe::egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive, textures::TexturesDelta};
use eframe::egui::{Color32, TextureId};
use std::collections::HashMap;

struct Texture { size: [usize; 2], pixels: Vec<Color32> }
#[derive(Default)]
pub struct Painter { textures: HashMap<TextureId, Texture> }

impl Painter {
    pub fn update(&mut self, delta: &mut TexturesDelta) {
        for (id, changes) in delta.set.drain() { for change in changes {
            let ImageData::Color(image) = &change.image;
            let Some([left, top]) = change.pos else {
                self.textures.insert(id, Texture { size: image.resolution(), pixels: image.pixels().to_vec() });
                continue;
            };
            let Some(texture) = self.textures.get_mut(&id) else { continue };
            for (row, pixels) in image.pixels().chunks_exact(image.width().max(1)).enumerate() {
                let start = (top + row) * texture.size[0] + left;
                if let Some(target) = texture.pixels.get_mut(start..start + pixels.len()) { target.copy_from_slice(pixels) }
            }
        } }
    }
    /// After painting, because the last picture may still use them.
    pub fn forget(&mut self, delta: &mut TexturesDelta) { for id in delta.free.drain() { self.textures.remove(&id); } }

    /// Pixels as Wayland wants them: blue, green, red, alpha, with the colors already multiplied by alpha.
    pub fn paint(&self, shapes: &[ClippedPrimitive], [width, height]: [usize; 2], scale: f32) -> Vec<u8> {
        let mut canvas = vec![[0.0f32; 4]; width * height];
        for shape in shapes {
            let Primitive::Mesh(mesh) = &shape.primitive else { continue };
            let Some(texture) = self.textures.get(&mesh.texture_id) else { continue };
            let edge = |value: f32, limit: usize| (value * scale).round().clamp(0.0, limit as f32) as usize;
            let clip = [edge(shape.clip_rect.min.x, width), edge(shape.clip_rect.min.y, height), edge(shape.clip_rect.max.x, width), edge(shape.clip_rect.max.y, height)];
            for corners in mesh.indices.chunks_exact(3) { triangle(&mut canvas, width, clip, mesh, [corners[0], corners[1], corners[2]], texture, scale) }
        }
        canvas.iter().flat_map(|[r, g, b, a]| [b, g, r, a].map(|c| c.round().clamp(0.0, 255.0) as u8)).collect()
    }
}

fn triangle(canvas: &mut [[f32; 4]], width: usize, clip: [usize; 4], mesh: &Mesh, corners: [u32; 3], texture: &Texture, scale: f32) {
    let mut v = corners.map(|i| mesh.vertices[i as usize]);
    let area = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let mut p = v.map(|v| [v.pos.x * scale, v.pos.y * scale]);
    let mut whole = area(p[0], p[1], p[2]);
    if whole < 0.0 { v.swap(1, 2); p.swap(1, 2); whole = -whole }
    if whole <= f32::EPSILON { return }
    let low = |axis: usize| p.iter().map(|p| p[axis]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
    let high = |axis: usize| p.iter().map(|p| p[axis]).fold(f32::MIN, f32::max).ceil().max(0.0) as usize;
    // Two triangles share an edge. Only the one it is a top or left edge of gets the pixels on it, else they are mixed twice.
    let owns = |a: [f32; 2], b: [f32; 2]| b[1] < a[1] || (a[1] == b[1] && b[0] > a[0]);
    let owned = [owns(p[1], p[2]), owns(p[2], p[0]), owns(p[0], p[1])];
    let colors = v.map(|v| v.color.to_array().map(f32::from));
    let flat = (v[0].uv == v[1].uv && v[1].uv == v[2].uv).then(|| sample(texture, v[0].uv.x, v[0].uv.y));
    for y in low(1).max(clip[1])..high(1).min(clip[3]) { for x in low(0).max(clip[0])..high(0).min(clip[2]) {
        let at = [x as f32 + 0.5, y as f32 + 0.5];
        let w = [area(p[1], p[2], at), area(p[2], p[0], at), area(p[0], p[1], at)];
        if (0..3).any(|i| w[i] < 0.0 || (w[i] == 0.0 && !owned[i])) { continue }
        let mix = |values: [f32; 3]| (values[0] * w[0] + values[1] * w[1] + values[2] * w[2]) / whole;
        let texel = flat.unwrap_or_else(|| sample(texture, mix(v.map(|v| v.uv.x)), mix(v.map(|v| v.uv.y))));
        let color: [f32; 4] = std::array::from_fn(|c| mix(colors.map(|k| k[c])) * texel[c] / 255.0);
        let target = &mut canvas[y * width + x];
        for c in 0..4 { target[c] = color[c] + target[c] * (1.0 - color[3] / 255.0) }
    } }
}

/// The color between the four nearest pixels of the texture.
fn sample(texture: &Texture, u: f32, v: f32) -> [f32; 4] {
    let [width, height] = texture.size;
    let (x, y) = ((u * width as f32 - 0.5).max(0.0), (v * height as f32 - 0.5).max(0.0));
    let (left, top) = (x as usize, y as usize);
    let pixel = |x: usize, y: usize| texture.pixels.get(y.min(height - 1) * width + x.min(width - 1)).map_or([0.0; 4], |c| c.to_array().map(f32::from));
    let (across, down) = (x - left as f32, y - top as f32);
    let (a, b, c, d) = (pixel(left, top), pixel(left + 1, top), pixel(left, top + 1), pixel(left + 1, top + 1));
    std::array::from_fn(|i| (a[i] * (1.0 - across) + b[i] * across) * (1.0 - down) + (c[i] * (1.0 - across) + d[i] * across) * down)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Rect, pos2, vec2};
    fn painter() -> Painter {
        Painter { textures: HashMap::from([(TextureId::default(), Texture { size: [2, 1], pixels: vec![Color32::WHITE, Color32::TRANSPARENT] })]) }
    }
    fn square(from: f32, to: f32, color: Color32, clip: f32) -> ClippedPrimitive {
        let mut mesh = Mesh::default();
        mesh.add_rect_with_uv(Rect::from_min_max(pos2(from, from), pos2(to, to)), Rect::from_min_size(pos2(0.25, 0.5), vec2(0.0, 0.0)), color);
        ClippedPrimitive { clip_rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(clip, clip)), primitive: Primitive::Mesh(mesh) }
    }
    fn at(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] { pixels[(y * width + x) * 4..][..4].try_into().unwrap() }

    #[test] fn paints_every_pixel_once() {
        // The diagonal of the two triangles runs through pixel centers. Mixed twice, half of a color would be more than half.
        let half = Color32::from_rgba_premultiplied(100, 50, 20, 128);
        let pixels = painter().paint(&[square(0.0, 8.0, half, 100.0)], [8, 8], 1.0);
        assert!(pixels.chunks_exact(4).all(|p| p == [20, 50, 100, 128]));
    }
    #[test] fn keeps_to_the_clip_and_the_canvas() {
        let pixels = painter().paint(&[square(-5.0, 50.0, Color32::RED, 3.0)], [6, 6], 1.0);
        assert_eq!((at(&pixels, 6, 2, 2), at(&pixels, 6, 3, 2), at(&pixels, 6, 5, 5)), ([0, 0, 255, 255], [0; 4], [0; 4]));
        let scaled = painter().paint(&[square(0.0, 2.0, Color32::RED, 9.0)], [6, 6], 1.5);
        assert_eq!((at(&scaled, 6, 2, 2), at(&scaled, 6, 3, 3)), ([0, 0, 255, 255], [0; 4]));
    }
    #[test] fn mixes_with_what_is_beneath() {
        let pixels = painter().paint(&[square(0.0, 2.0, Color32::from_rgb(200, 0, 0), 9.0), square(0.0, 2.0, Color32::from_rgba_premultiplied(0, 100, 0, 127), 9.0)], [2, 2], 1.0);
        assert_eq!(at(&pixels, 2, 0, 0), [0, 100, 100, 255]);
    }
}
