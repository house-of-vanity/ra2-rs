//! Small deterministic 2D compositor for the original GUI artwork and bitmap fonts.
use bevy::prelude::*;
use ra2_formats::giff::BitmapFont;

#[derive(Clone)]
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}
impl Pixels {
    pub fn blank(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            rgba: vec![0; width * height * 4],
        }
    }
    pub fn bounds(&self) -> Rect {
        Rect::from_corners(Vec2::ZERO, Vec2::new(self.width as f32, self.height as f32))
    }
    pub(crate) fn pixel(&mut self, x: i32, y: i32, color: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let at = (y as usize * self.width + x as usize) * 4;
        if color[3] == 0 {
            return;
        }
        // Opaque source, or nothing underneath yet: the blend reduces to a copy.
        if color[3] == 255 || self.rgba[at + 3] == 0 {
            self.rgba[at..at + 4].copy_from_slice(&color);
            return;
        }
        let sa = color[3] as f32 / 255.0;
        let da = self.rgba[at + 3] as f32 / 255.0;
        let alpha = sa + da * (1.0 - sa);
        for (i, &source) in color.iter().enumerate().take(3) {
            self.rgba[at + i] = ((source as f32 * sa + self.rgba[at + i] as f32 * da * (1.0 - sa))
                / alpha)
                .round() as u8;
        }
        self.rgba[at + 3] = (alpha * 255.0).round() as u8;
    }
    pub fn clear(&mut self, rect: Rect) {
        let r = rect.intersect(self.bounds());
        for y in r.min.y.ceil() as usize..r.max.y.max(0.0) as usize {
            for x in r.min.x.ceil() as usize..r.max.x.max(0.0) as usize {
                self.rgba[(y * self.width + x) * 4..(y * self.width + x) * 4 + 4].fill(0);
            }
        }
    }
    pub fn fill(&mut self, rect: Rect, color: [f32; 4], clip: Rect) {
        let r = rect.intersect(clip).intersect(self.bounds());
        let color = color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        // Cover pixel centres consistently. Percent-based widget positions are
        // fractional; ceil(min)..floor(max) erased one-pixel bottom/right edges.
        for y in (r.min.y - 0.5).ceil() as i32..(r.max.y - 0.5).ceil() as i32 {
            for x in (r.min.x - 0.5).ceil() as i32..(r.max.x - 0.5).ceil() as i32 {
                self.pixel(x, y, color);
            }
        }
    }
    pub fn border(&mut self, rect: Rect, width: f32, color: [f32; 4], clip: Rect) {
        self.fill(
            Rect::from_corners(rect.min, Vec2::new(rect.max.x, rect.min.y + width)),
            color,
            clip,
        );
        self.fill(
            Rect::from_corners(Vec2::new(rect.min.x, rect.max.y - width), rect.max),
            color,
            clip,
        );
        self.fill(
            Rect::from_corners(rect.min, Vec2::new(rect.min.x + width, rect.max.y)),
            color,
            clip,
        );
        self.fill(
            Rect::from_corners(Vec2::new(rect.max.x - width, rect.min.y), rect.max),
            color,
            clip,
        );
    }
    pub fn line(&mut self, a: Vec2, b: Vec2, width: f32, color: [f32; 4], clip: Rect) {
        let steps = a.distance(b).ceil().max(1.0) as usize;
        for i in 0..=steps {
            let p = a.lerp(b, i as f32 / steps as f32);
            let min = (p - Vec2::splat(width * 0.5)).floor();
            self.fill(
                Rect::from_corners(min, min + Vec2::splat(width.ceil().max(1.0))),
                color,
                clip,
            );
        }
    }
    pub fn image(&mut self, source: &Pixels, rect: Rect, tint: [f32; 4], alpha: bool, clip: Rect) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let r = rect.intersect(clip).intersect(self.bounds());
        let (x0, x1) = (r.min.x.ceil() as i32, r.max.x as i32);
        if x1 <= x0 {
            return;
        }
        // The source column depends only on x: compute it once instead of per pixel.
        let columns: Vec<usize> = (x0..x1)
            .map(|x| {
                (((x as f32 - rect.min.x) / rect.width() * source.width as f32) as usize)
                    .min(source.width - 1)
            })
            .collect();
        let neutral = tint.iter().all(|&t| t == 1.0);
        for y in r.min.y.ceil() as i32..r.max.y as i32 {
            let sy = (((y as f32 - rect.min.y) / rect.height() * source.height as f32) as usize)
                .min(source.height - 1);
            let row = sy * source.width;
            for (x, &sx) in (x0..x1).zip(&columns) {
                let at = (row + sx) * 4;
                let mut color = [0; 4];
                color.copy_from_slice(&source.rgba[at..at + 4]);
                if !neutral {
                    for i in 0..4 {
                        color[i] = (color[i] as f32 * tint[i]).clamp(0.0, 255.0) as u8;
                    }
                }
                if !alpha {
                    color[3] = (255.0 * tint[3]) as u8;
                }
                self.pixel(x, y, color);
            }
        }
    }
    /// Repeat at native texel size, preserving the original metal pattern frequency.
    pub fn tiled(&mut self, source: &Pixels, rect: Rect, tint: [f32; 4], alpha: bool, clip: Rect) {
        if source.width == 0 || source.height == 0 {
            return;
        }
        let clip = rect.intersect(clip).intersect(self.bounds());
        let mut y = rect.min.y;
        while y < clip.max.y {
            let mut x = rect.min.x;
            while x < clip.max.x {
                self.image(
                    source,
                    Rect::from_corners(
                        Vec2::new(x, y),
                        Vec2::new(x + source.width as f32, y + source.height as f32),
                    ),
                    tint,
                    alpha,
                    clip,
                );
                x += source.width as f32;
            }
            y += source.height as f32;
        }
    }
    pub fn text(
        &mut self,
        font: &BitmapFont,
        text: &str,
        origin: Vec2,
        color: [f32; 4],
        clip: Rect,
        wrap: bool,
    ) -> Vec2 {
        let mut pen = origin;
        let mut max_x = origin.x;
        for word in text.replace("\\n", "\n").split_inclusive([' ', '\n']) {
            let line = word.trim_end_matches('\n');
            if wrap && pen.x > origin.x && pen.x + font.measure(line) > clip.max.x {
                pen.x = origin.x;
                pen.y += font.line_height as f32;
            }
            pen.x += self.text_line(font, line, pen, color, clip);
            max_x = max_x.max(pen.x);
            if word.ends_with('\n') {
                pen.x = origin.x;
                pen.y += font.line_height as f32;
            }
        }
        Vec2::new(max_x - origin.x, pen.y - origin.y + font.line_height as f32)
    }
    /// Draw one literal line, including backslashes in editable paths and names.
    pub fn text_line(
        &mut self,
        font: &BitmapFont,
        text: &str,
        origin: Vec2,
        color: [f32; 4],
        clip: Rect,
    ) -> f32 {
        let mut pen = origin.round();
        for ch in text.chars() {
            let Some(g) = font.glyph(ch) else {
                continue;
            };
            let x0 = (g.uv[0] * font.width as f32).round() as usize;
            let y0 = (g.uv[1] * font.height as f32).round() as usize;
            let x1 = (g.uv[2] * font.width as f32).round() as usize;
            let y1 = (g.uv[3] * font.height as f32).round() as usize;
            for sy in y0..y1.min(font.height) {
                for sx in x0..x1.min(font.width) {
                    let x = pen.x + g.left as f32 + (sx - x0) as f32;
                    let y = pen.y - g.top as f32 + (sy - y0) as f32;
                    if !clip.contains(Vec2::new(x, y)) {
                        continue;
                    }
                    let at = (sy * font.width + sx) * 4;
                    let mut pixel = [0; 4];
                    for i in 0..4 {
                        pixel[i] = (font.rgba[at + i] as f32 * color[i]).clamp(0.0, 255.0) as u8;
                    }
                    self.pixel(x.round() as i32, y.round() as i32, pixel);
                }
            }
            pen.x += g.advance as f32;
        }
        pen.x - origin.x.round()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fractional_widget_bounds_keep_all_four_single_pixel_borders() {
        let mut pixels = Pixels::blank(16, 16);
        let rect = Rect::from_corners(Vec2::new(2.2, 2.2), Vec2::new(12.2, 12.2));
        pixels.border(rect, 1., [1.; 4], pixels.bounds());
        let opaque = |x: usize, y: usize| pixels.rgba[(y * 16 + x) * 4 + 3] == 255;
        for at in 2..12 {
            assert!(opaque(at, 2) && opaque(at, 11) && opaque(2, at) && opaque(11, at));
        }
        assert!(!opaque(7, 7));
    }
}
