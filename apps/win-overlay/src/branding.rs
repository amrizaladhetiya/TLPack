use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, PathBuilder, Pixmap,
    Point, RadialGradient, SpreadMode, Stroke, Transform,
};

use crate::renderer::build_rounded_rect_path;

/// Renders the official TLPack Concept A logo (Monogram `TL` + Cyan Viewfinder on dark slate
/// squircle) at `(x, y)` with side length `size` onto `pixmap` using pure-CPU `tiny-skia`.
pub fn draw_tlpack_logo(pixmap: &mut Pixmap, x: f32, y: f32, size: f32) {
    if size < 4.0 {
        return;
    }
    let s = size / 512.0;

    // 1. Dark slate squircle backdrop with subtle vertical-diagonal gradient.
    let bg_x = x + 20.0 * s;
    let bg_y = y + 20.0 * s;
    let bg_w = 472.0 * s;
    let bg_r = 108.0 * s;

    if let Some(bg_path) = build_rounded_rect_path(bg_x, bg_y, bg_w, bg_w, bg_r) {
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(bg_x, bg_y),
            Point::from_xy(bg_x + bg_w, bg_y + bg_w),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(20, 36, 61, 255)),
                GradientStop::new(0.55, Color::from_rgba8(13, 22, 40, 255)),
                GradientStop::new(1.0, Color::from_rgba8(8, 13, 24, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            };
            pixmap.fill_path(
                &bg_path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }

        // Subtle soft cyan glow centered behind the TL monogram.
        let center = Point::from_xy(x + 256.0 * s, y + 238.0 * s);
        if let Some(glow) = RadialGradient::new(
            center,
            0.0,
            center,
            215.0 * s,
            vec![
                GradientStop::new(0.0, Color::from_rgba8(34, 211, 238, 56)),
                GradientStop::new(1.0, Color::from_rgba8(34, 211, 238, 0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint {
                shader: glow,
                anti_alias: true,
                ..Paint::default()
            };
            pixmap.fill_path(
                &bg_path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }

        // Crisp subtle rim so the icon stands out on both light and dark taskbars/surfaces.
        let mut rim_paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        rim_paint.set_color(Color::from_rgba8(30, 58, 95, 255));
        let rim_stroke = Stroke {
            width: (10.0 * s).max(1.0),
            ..Stroke::default()
        };
        pixmap.stroke_path(
            &bg_path,
            &rim_paint,
            &rim_stroke,
            Transform::identity(),
            None,
        );
    }

    // 2. Four bright electric cyan viewfinder corner brackets.
    if let Some(cyan_shader) = LinearGradient::new(
        Point::from_xy(x + 68.0 * s, y + 68.0 * s),
        Point::from_xy(x + 444.0 * s, y + 444.0 * s),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(103, 232, 249, 255)),
            GradientStop::new(0.5, Color::from_rgba8(34, 211, 238, 255)),
            GradientStop::new(1.0, Color::from_rgba8(14, 165, 233, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let bracket_paint = Paint {
            shader: cyan_shader,
            anti_alias: true,
            ..Paint::default()
        };
        let stroke_w = if size <= 24.0 {
            (40.0 * s).max(1.6)
        } else {
            (32.0 * s).max(1.8)
        };
        let bracket_stroke = Stroke {
            width: stroke_w,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };

        let brackets = [
            // Top-Left
            (
                (76.0, 164.0),
                (76.0, 102.0),
                (76.0, 76.0),
                (102.0, 76.0),
                (164.0, 76.0),
            ),
            // Top-Right
            (
                (348.0, 76.0),
                (410.0, 76.0),
                (436.0, 76.0),
                (436.0, 102.0),
                (436.0, 164.0),
            ),
            // Bottom-Left
            (
                (76.0, 348.0),
                (76.0, 410.0),
                (76.0, 436.0),
                (102.0, 436.0),
                (164.0, 436.0),
            ),
            // Bottom-Right
            (
                (348.0, 436.0),
                (410.0, 436.0),
                (436.0, 436.0),
                (436.0, 410.0),
                (436.0, 348.0),
            ),
        ];

        for (p0, p1, ctrl, p2, p3) in brackets {
            let mut pb = PathBuilder::new();
            pb.move_to(x + p0.0 * s, y + p0.1 * s);
            pb.line_to(x + p1.0 * s, y + p1.1 * s);
            pb.quad_to(
                x + ctrl.0 * s,
                y + ctrl.1 * s,
                x + p2.0 * s,
                y + p2.1 * s,
            );
            pb.line_to(x + p3.0 * s, y + p3.1 * s);
            if let Some(path) = pb.finish() {
                pixmap.stroke_path(
                    &path,
                    &bracket_paint,
                    &bracket_stroke,
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    // 3. Bold geometric `T` monogram (crisp white).
    let mr = if size <= 24.0 { 1.0 } else { (10.0 * s).max(1.0) };
    let mut white_paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    white_paint.set_color(Color::from_rgba8(248, 250, 252, 255));
    for (rx, ry, rw, rh) in [
        (120.0, 154.0, 136.0, 48.0),
        (164.0, 182.0, 48.0, 178.0),
    ] {
        if let Some(path) =
            build_rounded_rect_path(x + rx * s, y + ry * s, rw * s, rh * s, mr)
        {
            pixmap.fill_path(
                &path,
                &white_paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    // 4. Bold geometric `L` monogram (vibrant sky-cyan gradient).
    if let Some(l_shader) = LinearGradient::new(
        Point::from_xy(x + 278.0 * s, y + 154.0 * s),
        Point::from_xy(x + 392.0 * s, y + 360.0 * s),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(125, 211, 252, 255)),
            GradientStop::new(1.0, Color::from_rgba8(34, 211, 238, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let l_paint = Paint {
            shader: l_shader,
            anti_alias: true,
            ..Paint::default()
        };
        for (rx, ry, rw, rh) in [
            (278.0, 154.0, 48.0, 206.0),
            (278.0, 312.0, 114.0, 48.0),
        ] {
            if let Some(path) =
                build_rounded_rect_path(x + rx * s, y + ry * s, rw * s, rh * s, mr)
            {
                pixmap.fill_path(
                    &path,
                    &l_paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

/// Renders the Concept A logo into straight (unpremultiplied) RGBA8 bytes for the System Tray icon.
pub fn render_tray_logo_rgba(size: u32) -> Result<Vec<u8>, String> {
    let mut pixmap = Pixmap::new(size, size)
        .ok_or_else(|| format!("failed to allocate {size}x{size} tray icon pixmap"))?;
    draw_tlpack_logo(&mut pixmap, 0.0, 0.0, size as f32);

    // Unpremultiply tiny-skia premultiplied RGBA8 -> straight RGBA8 expected by `tray_icon::Icon`.
    let mut rgba = pixmap.take();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let a16 = u16::from(a);
            px[0] = ((u16::from(px[0]) * 255 + a16 / 2) / a16).min(255) as u8;
            px[1] = ((u16::from(px[1]) * 255 + a16 / 2) / a16).min(255) as u8;
            px[2] = ((u16::from(px[2]) * 255 + a16 / 2) / a16).min(255) as u8;
        }
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_concept_a_tray_logo_with_crisp_opaque_center_and_transparent_corners() {
        let rgba = render_tray_logo_rgba(32).expect("tray logo render should succeed");
        assert_eq!(rgba.len(), 32 * 32 * 4);
        // Outer corner pixel (0, 0) stays transparent outside squircle.
        assert_eq!(rgba[3], 0);
        // Center area contains visible non-transparent pixels.
        let center_idx = (16 * 32 + 16) * 4;
        assert_eq!(rgba[center_idx + 3], 255);
    }
}
