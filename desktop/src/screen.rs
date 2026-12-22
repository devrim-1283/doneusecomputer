//! Maps between screenshot pixels, which the model sees, and desktop points, and makes the picture itself.
use crate::base::*;
use crate::platform::{Rect, os};
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder, imageops};

#[derive(Clone, Copy, Debug)]
pub struct Frame { pub bounds: Rect, pub max_edge: u32 }

impl Frame {
    pub fn scale(&self) -> f64 { (self.max_edge as f64 / self.bounds.w.max(self.bounds.h).max(1) as f64).min(1.0) }
    pub fn width(&self) -> i32 { (self.bounds.w as f64 * self.scale()).round() as i32 }
    pub fn height(&self) -> i32 { (self.bounds.h as f64 * self.scale()).round() as i32 }
    pub fn point(&self, x: f64, y: f64) -> Res<(i32, i32)> {
        if !(0.0..self.width() as f64).contains(&x) || !(0.0..self.height() as f64).contains(&y) {
            return Err(format!("({}, {}) is outside the {}x{} screenshot.", x as i64, y as i64, self.width(), self.height()));
        }
        Ok((self.bounds.x + (x / self.scale()) as i32, self.bounds.y + (y / self.scale()) as i32))
    }
    pub fn pixel(&self, x: i32, y: i32) -> (i32, i32) {
        (((x - self.bounds.x) as f64 * self.scale()).round() as i32, ((y - self.bounds.y) as f64 * self.scale()).round() as i32)
    }
    /// A part of the screenshot in desktop points.
    pub fn region(&self, numbers: &[f64]) -> Res<Rect> {
        let [x, y, w, h] = numbers else { return Err("region must be [x, y, width, height].".into()) };
        let part = |value: &f64| (value / self.scale()).round() as i32;
        let asked = Rect { x: self.bounds.x + part(x), y: self.bounds.y + part(y), w: part(w), h: part(h) };
        asked.overlap(&self.bounds).filter(|r| r.w >= 10 && r.h >= 10).ok_or_else(|| "region is outside the screenshot or smaller than 10x10.".into())
    }

    /// The picture stays in memory and is never written to disk. `hidden` windows are blacked out, so the model never
    /// sees them.
    pub fn capture(&self, region: Option<Rect>, hidden: &[Rect], own: Option<Rect>) -> Res<Vec<u8>> {
        let area = region.unwrap_or(self.bounds);
        let mut picture = os::capture(area, own.and_then(|o| o.overlap(&area)))?;
        for part in hidden.iter().filter_map(|h| h.overlap(&area)) {
            for y in part.y..part.y + part.h { for x in part.x..part.x + part.w {
                picture.put_pixel((x - area.x) as u32, (y - area.y) as u32, Rgb([0, 0, 0]));
            } }
        }
        let zoom = self.max_edge as f64 / area.w.max(area.h) as f64;
        let zoom = if region.is_some() { zoom.min(4.0) } else { zoom.min(1.0) };
        encode(&resize(picture, zoom))
    }
}

fn resize(picture: RgbImage, zoom: f64) -> RgbImage {
    if (zoom - 1.0).abs() < 0.001 { return picture }
    let size = |edge: u32| ((edge as f64 * zoom).round() as u32).max(1);
    imageops::resize(&picture, size(picture.width()), size(picture.height()), imageops::FilterType::Triangle)
}
fn encode(picture: &RgbImage) -> Res<Vec<u8>> {
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 60).encode_image(picture).map_err(|e| e.to_string())?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn maps_both_ways() {
        let frame = Frame { bounds: Rect { x: -2880, y: 0, w: 2880, h: 1800 }, max_edge: 1440 };
        assert_eq!((frame.width(), frame.height()), (1440, 900));
        assert_eq!(frame.point(100.0, 50.0).unwrap(), (-2680, 100));
        assert_eq!(frame.pixel(-2680, 100), (100, 50));
        assert!(frame.point(1440.0, 0.0).is_err() && frame.point(-1.0, 0.0).is_err());
        assert_eq!(frame.region(&[10.0, 10.0, 100.0, 50.0]).unwrap(), Rect { x: -2860, y: 20, w: 200, h: 100 });
        assert!(frame.region(&[1430.0, 890.0, 2.0, 2.0]).is_err() && frame.region(&[1.0]).is_err());
    }
}
