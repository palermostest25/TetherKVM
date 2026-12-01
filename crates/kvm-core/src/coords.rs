//! Mapping between window pixels and target-screen coordinates.
//!
//! All inputs are in *physical* pixels (what the windowing system reports
//! for cursor positions and surface sizes), so HiDPI scaling needs no
//! special handling beyond converting logical UI sizes (toolbar height)
//! with the scale factor, see [`logical_to_physical`].

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.w).min(o.x + o.w);
        let y1 = (self.y + self.h).min(o.y + o.h);
        Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, Default,
)]
pub enum ScaleMode {
    /// Largest size that fits the viewport, preserving aspect ratio
    /// (letterboxed / pillarboxed).
    #[default]
    Fit,
    /// One video pixel per physical screen pixel.
    Native,
    /// Fill the viewport preserving aspect ratio, cropping the overflow
    /// (pan to see the rest).
    Fill,
}

/// View state chosen by the user.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub mode: ScaleMode,
    /// Additional zoom on top of the scale mode (1.0 = none).
    pub zoom: f64,
    /// Point of the frame (normalised 0..1) shown at the viewport centre
    /// when the frame is larger than the viewport.
    pub pan: (f64, f64),
    /// Display aspect ratio override (w/h); `None` uses square pixels.
    pub aspect_override: Option<f64>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            mode: ScaleMode::Fit,
            zoom: 1.0,
            pan: (0.5, 0.5),
            aspect_override: None,
        }
    }
}

pub const MIN_ZOOM: f64 = 1.0;
pub const MAX_ZOOM: f64 = 8.0;

/// The resolved placement of the frame on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Where the *entire* frame is drawn (may extend past the viewport).
    pub frame_rect: Rect,
    /// The viewport the frame is clipped to.
    pub viewport: Rect,
    /// Frame size in pixels.
    pub frame_w: u32,
    pub frame_h: u32,
}

impl View {
    pub fn clamp(&mut self) {
        self.zoom = if self.zoom.is_finite() {
            self.zoom.clamp(MIN_ZOOM, MAX_ZOOM)
        } else {
            1.0
        };
        let fix = |v: f64| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        self.pan = (fix(self.pan.0), fix(self.pan.1));
    }

    pub fn place(&self, viewport: Rect, frame_w: u32, frame_h: u32) -> Option<Placement> {
        if frame_w == 0 || frame_h == 0 || viewport.w <= 0.0 || viewport.h <= 0.0 {
            return None;
        }
        let fw = frame_w as f64;
        // Display height in "square" pixels when an aspect override applies.
        let fh = match self.aspect_override {
            Some(a) if a > 0.0 && a.is_finite() => fw / a,
            _ => frame_h as f64,
        };
        let base = match self.mode {
            ScaleMode::Fit => (viewport.w / fw).min(viewport.h / fh),
            ScaleMode::Fill => (viewport.w / fw).max(viewport.h / fh),
            ScaleMode::Native => 1.0,
        };
        let zoom = if self.zoom.is_finite() {
            self.zoom.clamp(MIN_ZOOM, MAX_ZOOM)
        } else {
            1.0
        };
        let s = base * zoom;
        let dw = fw * s;
        let dh = fh * s;
        let axis = |vstart: f64, vlen: f64, dlen: f64, pan: f64| -> f64 {
            if dlen <= vlen {
                vstart + (vlen - dlen) / 2.0
            } else {
                let half = vlen / (2.0 * dlen);
                let p = if pan.is_finite() {
                    pan.clamp(half, 1.0 - half)
                } else {
                    0.5
                };
                vstart + vlen / 2.0 - p * dlen
            }
        };
        let x = axis(viewport.x, viewport.w, dw, self.pan.0);
        let y = axis(viewport.y, viewport.h, dh, self.pan.1);
        Some(Placement {
            frame_rect: Rect::new(x, y, dw, dh),
            viewport,
            frame_w,
            frame_h,
        })
    }
}

impl Placement {
    /// Visible part of the frame on screen.
    pub fn visible_rect(&self) -> Rect {
        self.frame_rect.intersect(&self.viewport)
    }

    /// Normalised frame coordinates (0..1) for a screen point, or `None`
    /// when the point is outside the visible video (in the letterbox bars
    /// or outside the viewport).
    pub fn to_normalized(&self, px: f64, py: f64) -> Option<(f64, f64)> {
        if !self.visible_rect().contains(px, py) {
            return None;
        }
        Some(self.to_normalized_clamped(px, py))
    }

    /// Like [`to_normalized`](Self::to_normalized) but clamps points outside
    /// the video to its nearest edge. Used while dragging so that a drag
    /// that leaves the picture pins the target cursor to the edge.
    pub fn to_normalized_clamped(&self, px: f64, py: f64) -> (f64, f64) {
        let vis = self.visible_rect();
        let cx = px.clamp(vis.x, (vis.x + vis.w - 1e-6).max(vis.x));
        let cy = py.clamp(vis.y, (vis.y + vis.h - 1e-6).max(vis.y));
        let u = (cx - self.frame_rect.x) / self.frame_rect.w;
        let v = (cy - self.frame_rect.y) / self.frame_rect.h;
        (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0))
    }

    /// CH9329 absolute coordinates (0..=4095) for normalised coordinates.
    pub fn normalized_to_abs(u: f64, v: f64) -> (u16, u16) {
        (crate::ch9329::to_abs(u, 1.0), crate::ch9329::to_abs(v, 1.0))
    }

    /// Target pixel for normalised coordinates (for status display).
    pub fn normalized_to_pixel(&self, u: f64, v: f64) -> (u32, u32) {
        let x = (u * self.frame_w as f64)
            .floor()
            .clamp(0.0, (self.frame_w - 1) as f64);
        let y = (v * self.frame_h as f64)
            .floor()
            .clamp(0.0, (self.frame_h - 1) as f64);
        (x as u32, y as u32)
    }

    /// Screen position for normalised coordinates.
    pub fn from_normalized(&self, u: f64, v: f64) -> (f64, f64) {
        (
            self.frame_rect.x + u * self.frame_rect.w,
            self.frame_rect.y + v * self.frame_rect.h,
        )
    }

    /// Screen pixels per frame pixel.
    pub fn scale(&self) -> f64 {
        self.frame_rect.w / self.frame_w as f64
    }
}

/// Zoom around a screen point keeping the frame point under it fixed.
pub fn zoom_at(view: &mut View, viewport: Rect, fw: u32, fh: u32, px: f64, py: f64, factor: f64) {
    let Some(before) = view.place(viewport, fw, fh) else {
        return;
    };
    let (u, v) = before.to_normalized_clamped(px, py);
    view.zoom = (view.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    let Some(after) = view.place(viewport, fw, fh) else {
        return;
    };
    // Choose pan so that (u,v) lands at (px,py):  px = vx + vw/2 - pan*dw + u*dw
    let dw = after.frame_rect.w;
    let dh = after.frame_rect.h;
    view.pan.0 = ((viewport.x + viewport.w / 2.0 - px) / dw + u).clamp(0.0, 1.0);
    view.pan.1 = ((viewport.y + viewport.h / 2.0 - py) / dh + v).clamp(0.0, 1.0);
}

/// Pan by a screen-space delta.
pub fn pan_by(view: &mut View, viewport: Rect, fw: u32, fh: u32, dx: f64, dy: f64) {
    let Some(p) = view.place(viewport, fw, fh) else {
        return;
    };
    // Start from the effective (clamped) pan so dragging feels immediate.
    let cur_u = (viewport.x + viewport.w / 2.0 - p.frame_rect.x) / p.frame_rect.w;
    let cur_v = (viewport.y + viewport.h / 2.0 - p.frame_rect.y) / p.frame_rect.h;
    view.pan.0 = (cur_u - dx / p.frame_rect.w).clamp(0.0, 1.0);
    view.pan.1 = (cur_v - dy / p.frame_rect.h).clamp(0.0, 1.0);
}

pub fn logical_to_physical(logical: f64, scale_factor: f64) -> f64 {
    logical
        * if scale_factor > 0.0 && scale_factor.is_finite() {
            scale_factor
        } else {
            1.0
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn fit_letterbox_wide_window() {
        // 1920x1080 frame in a 2000x1000 viewport: pillarbox.
        let p = View::default()
            .place(Rect::new(0.0, 0.0, 2000.0, 1000.0), 1920, 1080)
            .unwrap();
        let s = 1000.0 / 1080.0;
        assert!(approx(p.frame_rect.w, 1920.0 * s));
        assert!(approx(p.frame_rect.h, 1000.0));
        assert!(approx(p.frame_rect.x, (2000.0 - 1920.0 * s) / 2.0));
        // Clicks in the black bars do not map.
        assert_eq!(p.to_normalized(5.0, 500.0), None);
        // Centre maps to centre.
        let (u, v) = p.to_normalized(1000.0, 500.0).unwrap();
        assert!(approx(u, 0.5) && approx(v, 0.5));
        assert_eq!(Placement::normalized_to_abs(u, v), (2048, 2048));
    }

    #[test]
    fn fit_letterbox_tall_window_with_toolbar_offset() {
        // HiDPI: 800x900 logical at scale 2 with a 36 logical px toolbar.
        let scale = 2.0;
        let top = logical_to_physical(36.0, scale);
        let vp = Rect::new(0.0, top, 1600.0, 1800.0 - top);
        let p = View::default().place(vp, 1280, 720).unwrap();
        assert!(approx(p.frame_rect.w, 1600.0));
        assert!(approx(p.frame_rect.h, 900.0));
        let expected_y = top + (vp.h - 900.0) / 2.0;
        assert!(approx(p.frame_rect.y, expected_y));
        // Top-left pixel of the picture maps to (0,0).
        let (u, v) = p.to_normalized(0.0, expected_y).unwrap();
        assert_eq!(Placement::normalized_to_abs(u, v), (0, 0));
        // Bottom-right maps to the max.
        let (u, v) = p.to_normalized(1599.999, expected_y + 899.999).unwrap();
        assert_eq!(Placement::normalized_to_abs(u, v), (4095, 4095));
        // Just above the picture: no mapping.
        assert_eq!(p.to_normalized(800.0, expected_y - 1.0), None);
    }

    #[test]
    fn native_mode_and_target_pixels() {
        let p = View {
            mode: ScaleMode::Native,
            ..Default::default()
        }
        .place(Rect::new(0.0, 0.0, 3000.0, 2000.0), 1920, 1080)
        .unwrap();
        assert!(approx(p.scale(), 1.0));
        let (u, v) = p.to_normalized(540.0 + 100.0, 460.0 + 50.0).unwrap();
        assert_eq!(p.normalized_to_pixel(u, v), (100, 50));
    }

    #[test]
    fn zoom_and_pan_keep_point_under_cursor() {
        let vp = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let mut view = View::default();
        let before = view.place(vp, 1920, 1080).unwrap();
        let (u0, v0) = before.to_normalized(400.0, 300.0).unwrap();
        zoom_at(&mut view, vp, 1920, 1080, 400.0, 300.0, 2.0);
        assert!(approx(view.zoom, 2.0));
        let after = view.place(vp, 1920, 1080).unwrap();
        let (u1, v1) = after.to_normalized(400.0, 300.0).unwrap();
        assert!((u0 - u1).abs() < 1e-9 && (v0 - v1).abs() < 1e-9);
        // The zoomed frame covers the viewport completely.
        assert!(after.frame_rect.x <= 0.0 && after.frame_rect.y <= 0.0);
        assert!(after.frame_rect.x + after.frame_rect.w >= 1920.0);
        // Panning far right clamps at the frame edge.
        pan_by(&mut view, vp, 1920, 1080, -1e6, 0.0);
        let p = view.place(vp, 1920, 1080).unwrap();
        assert!(approx(p.frame_rect.x + p.frame_rect.w, 1920.0));
        let (u, _) = p.to_normalized(1919.9999, 10.0).unwrap();
        assert!(u > 0.9999);
    }

    #[test]
    fn zoom_is_clamped() {
        let vp = Rect::new(0.0, 0.0, 100.0, 100.0);
        let mut view = View::default();
        zoom_at(&mut view, vp, 100, 100, 50.0, 50.0, 1000.0);
        assert!(approx(view.zoom, MAX_ZOOM));
        zoom_at(&mut view, vp, 100, 100, 50.0, 50.0, 1e-9);
        assert!(approx(view.zoom, MIN_ZOOM));
        view.zoom = f64::NAN;
        view.clamp();
        assert!(approx(view.zoom, 1.0));
    }

    #[test]
    fn clamped_mapping_for_drags() {
        let p = View::default()
            .place(Rect::new(0.0, 0.0, 1000.0, 1000.0), 1000, 500)
            .unwrap();
        assert_eq!(p.to_normalized_clamped(-50.0, -50.0), (0.0, 0.0));
        let (u, v) = p.to_normalized_clamped(5000.0, 5000.0);
        assert!(u > 0.999 && v > 0.999);
        assert_eq!(Placement::normalized_to_abs(u, v), (4095, 4095));
    }

    #[test]
    fn degenerate_inputs() {
        assert!(View::default()
            .place(Rect::new(0.0, 0.0, 0.0, 10.0), 10, 10)
            .is_none());
        assert!(View::default()
            .place(Rect::new(0.0, 0.0, 10.0, 10.0), 0, 10)
            .is_none());
    }

    #[test]
    fn aspect_override() {
        // A 4:3 source scaled into a 1920x1080 frame shown at 4:3.
        let v = View {
            aspect_override: Some(4.0 / 3.0),
            ..Default::default()
        };
        let p = v
            .place(Rect::new(0.0, 0.0, 1600.0, 900.0), 1920, 1080)
            .unwrap();
        assert!(approx(p.frame_rect.h, 900.0));
        assert!(approx(p.frame_rect.w, 1200.0));
    }
}
