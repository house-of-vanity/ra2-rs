//! Antialiased overlay in workshop coordinates, independent of the legacy bitmap font.
use crate::legacy_ui::canvas::Pixels;
use ab_glyph::{Font, FontRef, ScaleFont, point};
use bevy::prelude::*;

pub(super) type Ink = [u8; 4];

pub(super) struct Drawing {
    pub pixels: Pixels,
    scale: f32,
    clip: Rect,
    font: FontRef<'static>,
}

impl Drawing {
    /// Sample a world-space RGBA slice into a rotated orthographic diagram.
    pub fn slice(&mut self, bounds: Rect, image: &Image, uv_at: impl Fn(Vec2) -> Vec2) {
        let Some(data) = image.data.as_ref() else {
            return;
        };
        let width = image.width() as usize;
        let height = image.height() as usize;
        let dimensions = Vec2::new(width as f32, height as f32);
        let lo = (bounds.min * self.scale).floor().as_ivec2();
        let hi = (bounds.max * self.scale).ceil().as_ivec2();
        let texel = |p: Vec2| uv_at(p / self.scale) * dimensions - Vec2::splat(0.5);
        let origin = texel(lo.as_vec2() + Vec2::splat(0.5));
        let dx = texel(Vec2::X) - texel(Vec2::ZERO);
        let dy = texel(Vec2::Y) - texel(Vec2::ZERO);
        // Average covered texels when the panel shrinks the 3D texture. This keeps
        // narrow clearance bands visible when the chassis turns diagonally.
        let samples = dx.length().max(dy.length()).ceil().clamp(1., 6.) as usize;
        let offsets: Vec<_> = (0..samples)
            .flat_map(|y| {
                (0..samples).map(move |x| {
                    dx * ((x as f32 + 0.5) / samples as f32 - 0.5)
                        + dy * ((y as f32 + 0.5) / samples as f32 - 0.5)
                })
            })
            .collect();
        let coverage = |at: Vec2| {
            if at.min_element() < 0. || at.x >= (width - 1) as f32 || at.y >= (height - 1) as f32 {
                return 0.;
            }
            let i = (at.y as usize * width + at.x as usize) * 4;
            let alpha = |offset: usize| data[i + offset + 3] as f32;
            let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
            mix(
                mix(alpha(0), alpha(4), at.x.fract()),
                mix(alpha(width * 4), alpha((width + 1) * 4), at.x.fract()),
                at.y.fract(),
            )
        };
        for y in lo.y..hi.y {
            let row = origin + dy * (y - lo.y) as f32;
            for x in lo.x..hi.x {
                let at = row + dx * (x - lo.x) as f32;
                let alpha = offsets
                    .iter()
                    .map(|offset| coverage(at + offset))
                    .sum::<f32>()
                    / offsets.len() as f32;
                if alpha >= 0.5 {
                    self.pixels
                        .pixel(x, y, [data[0], data[1], data[2], alpha.round() as u8]);
                }
            }
        }
    }

    pub fn new(size: usize) -> Self {
        Self::with_scale(size, size, size as f32 / 360.)
    }

    pub fn with_scale(width: usize, height: usize, scale: f32) -> Self {
        Self {
            pixels: Pixels::blank(width, height),
            scale,
            clip: Rect::new(0., 0., width as f32, height as f32),
            font: FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Ubuntu-Light.ttf"))
                .unwrap(),
        }
    }

    pub fn clipped(&mut self, bounds: Rect, draw: impl FnOnce(&mut Self)) {
        let previous = self.clip;
        // Integer, half-open pixel bounds for the diagram scissor.
        self.clip = previous.intersect(Rect::from_corners(
            (bounds.min * self.scale).ceil(),
            (bounds.max * self.scale).floor(),
        ));
        draw(self);
        self.clip = previous;
    }

    pub fn stroke(&mut self, a: Vec2, b: Vec2, width: f32, ink: Ink) {
        if !a.is_finite() || !b.is_finite() {
            return;
        }
        let (a, b) = (a * self.scale, b * self.scale);
        let radius = width * self.scale * 0.5;
        let pad = Vec2::splat(radius + 1.);
        let lo = (a.min(b) - pad).max(self.clip.min).floor().as_ivec2();
        let hi = (a.max(b) + pad).min(self.clip.max).ceil().as_ivec2();
        let v = b - a;
        let length = v.length_squared().max(1e-8);
        for y in lo.y..hi.y {
            // A diagonal can span the whole screen. Only sample its narrow band.
            let mut range = lo.x..hi.x;
            if v.y.abs() > 0.001 {
                let y = y as f32 + 0.5 - a.y;
                let x0 = a.x + v.x * ((y - pad.y) / v.y).clamp(0., 1.);
                let x1 = a.x + v.x * ((y + pad.y) / v.y).clamp(0., 1.);
                range = lo.x.max((x0.min(x1) - pad.x).floor() as i32)
                    ..hi.x.min((x0.max(x1) + pad.x).ceil() as i32);
            }
            for x in range {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
                let t = (p.dot(v) / length).clamp(0., 1.);
                let coverage = (radius + 0.5 - (p - v * t).length()).clamp(0., 1.);
                if coverage > 0. {
                    let mut color = ink;
                    color[3] = (coverage * ink[3] as f32) as u8;
                    self.pixels.pixel(x, y, color);
                }
            }
        }
    }

    pub fn outline(&mut self, ring: &[Vec2], width: f32, ink: Ink) {
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            self.stroke(a, b, width, ink);
        }
    }

    pub fn fill(&mut self, polygon: &[Vec2], ink: Ink) {
        if polygon.len() < 3 || !polygon.iter().all(|p| p.is_finite()) {
            return;
        }
        let lo = polygon
            .iter()
            .map(|p| p.y * self.scale)
            .fold(f32::INFINITY, f32::min)
            .floor()
            .max(self.clip.min.y) as usize;
        let hi = polygon
            .iter()
            .map(|p| p.y * self.scale)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(self.clip.max.y) as usize;
        let mut crossings = Vec::new();
        for row in lo..hi {
            let y = (row as f32 + 0.5) / self.scale;
            crossings.clear();
            for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
                if (a.y > y) != (b.y > y) {
                    crossings.push(self.scale * (a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y)));
                }
            }
            crossings.sort_by(f32::total_cmp);
            for pair in crossings.chunks_exact(2) {
                for x in (pair[0] - 0.5).ceil().max(self.clip.min.x) as i32
                    ..(pair[1] - 0.5).ceil().min(self.clip.max.x) as i32
                {
                    self.pixels.pixel(x, row as i32, ink);
                }
            }
        }
    }

    pub fn plate(&mut self, a: Vec2, b: Vec2) {
        let d = 3.;
        let corners = [
            a + Vec2::X * d,
            Vec2::new(b.x - d, a.y),
            Vec2::new(b.x, a.y + d),
            b - Vec2::Y * d,
            b - Vec2::X * d,
            Vec2::new(a.x + d, b.y),
            Vec2::new(a.x, b.y - d),
            a + Vec2::Y * d,
        ];
        self.fill(&corners, [22, 29, 32, 237]);
        self.outline(&corners, 0.6, [98, 115, 119, 164]);
    }

    /// Merge projected triangle spans before finding their outline. This keeps holes
    /// and recesses in the shadow while removing the model's internal triangle edges.
    pub fn footprint(&mut self, triangles: &[[Vec2; 3]]) {
        self.silhouette(triangles, [119, 215, 200, 255], 34.);
    }
    pub fn silhouette(&mut self, triangles: &[[Vec2; 3]], tint: Ink, fill: f32) {
        let (lo, hi) = triangles.iter().flatten().fold(
            (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
            |(lo, hi), &p| (lo.min(p), hi.max(p)),
        );
        let limit = Vec2::splat(self.pixels.width as f32);
        let pad = Vec2::splat(self.scale + 2.);
        let min = (lo * self.scale - pad).floor().clamp(Vec2::ZERO, limit);
        let max = (hi * self.scale + pad).ceil().clamp(Vec2::ZERO, limit);
        if (max - min).min_element() < 2. {
            return;
        }
        let (w, h) = ((max.x - min.x) as usize, (max.y - min.y) as usize);
        let mut spans = vec![Vec::<(f32, f32)>::new(); h * 2];
        for tri in triangles {
            let p = tri.map(|p| p * self.scale - min);
            let rows = p.map(|q| (q.y * 2. - 0.5).ceil().clamp(0., (h * 2) as f32) as usize);
            let first = *rows.iter().min().unwrap();
            let end = *rows.iter().max().unwrap();
            for (i, row) in spans[first..end].iter_mut().enumerate() {
                let y = ((first + i) as f32 + 0.5) * 0.5;
                let mut xs = (0..3).filter_map(|j| {
                    let (a, b) = (p[j], p[(j + 1) % 3]);
                    ((a.y > y) != (b.y > y)).then(|| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y))
                });
                if let (Some(a), Some(b)) = (xs.next(), xs.next()) {
                    row.push((a.min(b), a.max(b)));
                }
            }
        }
        let mut mask = vec![0.0_f32; w * h];
        for (i, row) in spans.iter_mut().enumerate() {
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut covered = 0.0_f32;
            for &(a, b) in row.iter() {
                let a = a.max(covered);
                let b = b.min(w as f32);
                if b <= a {
                    continue;
                }
                for x in a.floor() as usize..b.ceil() as usize {
                    mask[(i / 2) * w + x] += 0.5 * (((x + 1) as f32).min(b) - (x as f32).max(a));
                }
                covered = b;
            }
        }
        let r = (0.55 * self.scale).max(0.7);
        let sample = |x: f32, y: f32| {
            let x = x.clamp(0., (w - 1) as f32);
            let y = y.clamp(0., (h - 1) as f32);
            let (ix, iy) = (x as usize, y as usize);
            let (jx, jy) = ((ix + 1).min(w - 1), (iy + 1).min(h - 1));
            let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
            mix(
                mix(mask[iy * w + ix], mask[iy * w + jx], x.fract()),
                mix(mask[jy * w + ix], mask[jy * w + jx], x.fract()),
                y.fract(),
            )
        };
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32, y as f32);
                let edge = (sample(u + r, v) - sample(u - r, v))
                    .hypot(sample(u, v + r) - sample(u, v - r))
                    .min(1.);
                if fill == 0. {
                    let outer = (1.25 * self.scale).max(1.2);
                    let dark = (sample(u + outer, v) - sample(u - outer, v))
                        .hypot(sample(u, v + outer) - sample(u, v - outer))
                        .min(1.);
                    if dark > 0.01 {
                        self.pixels.pixel(
                            min.x as i32 + x as i32,
                            min.y as i32 + y as i32,
                            [23, 29, 31, (dark * 220.) as u8],
                        );
                    }
                }
                let alpha = fill * mask[y * w + x] + if fill == 0. { 220. } else { 160. } * edge;
                if alpha >= 1. {
                    self.pixels.pixel(
                        min.x as i32 + x as i32,
                        min.y as i32 + y as i32,
                        [tint[0], tint[1], tint[2], alpha.min(255.) as u8],
                    );
                }
            }
        }
    }

    pub fn text_width(&self, text: &str, size: f32) -> f32 {
        let font = self.font.as_scaled(size);
        text.chars().map(|c| font.h_advance(font.glyph_id(c))).sum()
    }

    pub fn text(&mut self, origin: Vec2, text: &str, size: f32, max_width: f32, ink: Ink) {
        let font = self.font.as_scaled(size * self.scale);
        let mut x = origin.x * self.scale;
        let right = (origin.x + max_width) * self.scale;
        let truncate = self.text_width(text, size) > max_width;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            let mut glyph = font.scaled_glyph(c);
            let advance = font.h_advance(glyph.id);
            let end = truncate
                && chars.peek().is_some()
                && x + advance + font.h_advance(font.glyph_id('…')) > right;
            if end {
                glyph = font.scaled_glyph('…');
            }
            glyph.position = point(x, origin.y * self.scale);
            if let Some(outline) = font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|col, row, coverage| {
                    let mut color = ink;
                    color[3] = (coverage * ink[3] as f32) as u8;
                    self.pixels.pixel(
                        bounds.min.x as i32 + col as i32,
                        bounds.min.y as i32 + row as i32,
                        color,
                    );
                });
            }
            if end {
                break;
            }
            x += advance;
        }
    }
}
