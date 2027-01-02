use crate::{
    floor_fit_manual::Fit,
    floor_gravity_manual::{Draft, Plane, PlaneProjection, ProjectedVec, Rejection, Report, Status, fit},
    manual_measurements_ui,
    text::Text,
};
use eframe::egui;

const FLOOR_COLOR: egui::Color32 = egui::Color32::from_rgb(86, 204, 242);
const AXIS_COLOR: egui::Color32 = egui::Color32::from_rgb(95, 108, 128);
const PANEL_BG: egui::Color32 = egui::Color32::from_rgb(24, 28, 36);
const PANEL_BORDER: egui::Color32 = egui::Color32::from_rgb(64, 74, 92);
const PROJECTION_SIZE: f32 = 108.0;
const SCALE_MAX_DEG: f32 = 15.0;

pub(crate) fn id() -> egui::Id {
    egui::Id::new("floor_gravity_independent")
}

pub(crate) fn purge(d: &mut Draft, ctx: &egui::Context) {
    manual_measurements_ui::purge(&mut d.editor, ctx, id());
}

fn status_color(status: Status) -> egui::Color32 {
    match status {
        Status::Consistent => egui::Color32::LIGHT_GREEN,
        Status::Warning => egui::Color32::YELLOW,
        Status::Critical => egui::Color32::LIGHT_RED,
    }
}

fn draw_arrow(
    painter: &egui::Painter,
    center: egui::Pos2,
    tip: egui::Pos2,
    color: egui::Color32,
    label: &str,
) {
    let stroke = egui::Stroke::new(2.0, color);
    painter.line_segment([center, tip], stroke);
    let delta = tip - center;
    let len = delta.length();
    if len >= 6.0 {
        let dir = delta / len;
        let perp = egui::vec2(-dir.y, dir.x);
        let head = 6.5_f32.min(len * 0.45);
        let p1 = tip - dir * head + perp * (head * 0.48);
        let p2 = tip - dir * head - perp * (head * 0.48);
        painter.add(egui::Shape::convex_polygon(vec![tip, p1, p2], color, egui::Stroke::NONE));
    }
    let label_offset = if len >= 1.0 { (delta / len) * 9.0 } else { egui::vec2(0.0, -9.0) };
    painter.text(
        tip + label_offset,
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(10.0),
        color,
    );
}

fn draw_degenerate_marker(
    painter: &egui::Painter,
    center: egui::Pos2,
    perp: f64,
    offset_x: f32,
    color: egui::Color32,
    label: &str,
) {
    let c = center + egui::vec2(offset_x, 0.0);
    painter.circle_stroke(c, 5.5, egui::Stroke::new(1.5, color));
    if perp >= 0.0 {
        painter.circle_filled(c, 1.8, color);
    } else {
        let d = 3.2;
        painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], egui::Stroke::new(1.4, color));
        painter.line_segment([c + egui::vec2(-d, d), c + egui::vec2(d, -d)], egui::Stroke::new(1.4, color));
    }
    painter.text(
        c + egui::vec2(0.0, -11.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(9.0),
        color,
    );
}

fn draw_angle_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    floor: ProjectedVec,
    imu: ProjectedVec,
    color: egui::Color32,
) {
    let (ProjectedVec::Arrow { h: fh, v: fv, .. }, ProjectedVec::Arrow { h: ih, v: iv, .. }) =
        (floor, imu)
    else {
        return;
    };
    let a0 = (-fv).atan2(fh);
    let mut delta = (-iv).atan2(ih) - a0;
    while delta > std::f64::consts::PI {
        delta -= 2.0 * std::f64::consts::PI;
    }
    while delta <= -std::f64::consts::PI {
        delta += 2.0 * std::f64::consts::PI;
    }
    if delta.abs() < 0.02 {
        return;
    }
    let steps = 16usize;
    let pts: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let ang = a0 + delta * t;
            center + egui::vec2(ang.cos() as f32 * radius, ang.sin() as f32 * radius)
        })
        .collect();
    painter.add(egui::Shape::line(pts, egui::Stroke::new(1.3, color.linear_multiply(0.8))));
}

fn draw_projection(ui: &mut egui::Ui, en: bool, proj: PlaneProjection, imu_color: egui::Color32) {
    let (title, h_neg, h_pos) = match proj.plane {
        Plane::FrontXY => (if en { "Front X-Y" } else { "Фронт X-Y" }, "-X", "+X"),
        Plane::SideZY => (if en { "Side Z-Y" } else { "Бок Z-Y" }, "-Z", "+Z"),
    };
    ui.vertical(|ui| {
        ui.set_min_width(PROJECTION_SIZE);
        ui.label(egui::RichText::new(title).small().strong());
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(PROJECTION_SIZE, PROJECTION_SIZE),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(rect);
        painter.rect(rect, 4.0, PANEL_BG, egui::Stroke::new(1.0, PANEL_BORDER));

        let center = rect.center();
        let radius = PROJECTION_SIZE * 0.34;
        painter.circle_stroke(center, radius, egui::Stroke::new(1.0, AXIS_COLOR));
        painter.line_segment(
            [center + egui::vec2(-radius - 4.0, 0.0), center + egui::vec2(radius + 4.0, 0.0)],
            egui::Stroke::new(1.0, AXIS_COLOR),
        );
        painter.line_segment(
            [center + egui::vec2(0.0, -radius - 4.0), center + egui::vec2(0.0, radius + 4.0)],
            egui::Stroke::new(1.0, AXIS_COLOR),
        );

        let axis_font = egui::FontId::proportional(9.5);
        painter.text(center + egui::vec2(0.0, -radius - 10.0), egui::Align2::CENTER_CENTER, "+Y", axis_font.clone(), AXIS_COLOR);
        painter.text(center + egui::vec2(0.0, radius + 10.0), egui::Align2::CENTER_CENTER, "-Y", axis_font.clone(), AXIS_COLOR);
        painter.text(center + egui::vec2(-radius - 11.0, 0.0), egui::Align2::CENTER_CENTER, h_neg, axis_font.clone(), AXIS_COLOR);
        painter.text(center + egui::vec2(radius + 11.0, 0.0), egui::Align2::CENTER_CENTER, h_pos, axis_font, AXIS_COLOR);

        // Draw arc first so arrows remain crisp on top.
        draw_angle_arc(&painter, center, radius * 0.48, proj.floor, proj.imu, imu_color);

        match proj.floor {
            ProjectedVec::Arrow { h, v, .. } => {
                let tip = center + egui::vec2(h as f32 * radius, -v as f32 * radius);
                draw_arrow(&painter, center, tip, FLOOR_COLOR, "N");
            }
            ProjectedVec::Degenerate { perp, .. } => {
                draw_degenerate_marker(&painter, center, perp, -8.0, FLOOR_COLOR, "N");
            }
        }
        match proj.imu {
            ProjectedVec::Arrow { h, v, .. } => {
                let tip = center + egui::vec2(h as f32 * radius, -v as f32 * radius);
                draw_arrow(&painter, center, tip, imu_color, "U");
            }
            ProjectedVec::Degenerate { perp, .. } => {
                draw_degenerate_marker(&painter, center, perp, 8.0, imu_color, "U");
            }
        }

        let caption = match proj.signed_angle_deg {
            Some(deg) if proj.anti_parallel => {
                if en {
                    format!("Anti-parallel ({deg:+.1}°)")
                } else {
                    format!("Противопол. ({deg:+.1}°)")
                }
            }
            Some(deg) => format!("Δ = {deg:+.1}°"),
            None => {
                if en {
                    "Perp. to plane".to_owned()
                } else {
                    "Перп. плоскости".to_owned()
                }
            }
        };
        ui.small(caption);
    });
}

fn draw_divergence_scale(ui: &mut egui::Ui, report: &Report, color: egui::Color32) {
    let width = (ui.available_width()).clamp(180.0, 244.0);
    let height = 28.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);

    let bar_y = rect.top() + 8.0;
    let bar_h = 8.0;
    let bar_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 2.0, bar_y),
        egui::pos2(rect.right() - 2.0, bar_y + bar_h),
    );
    let span = bar_rect.width();
    let x_for = |deg: f32| bar_rect.left() + (deg.clamp(0.0, SCALE_MAX_DEG) / SCALE_MAX_DEG) * span;

    // Fixed 3° / 8° threshold bands (never modified).
    painter.rect_filled(
        egui::Rect::from_min_max(bar_rect.min, egui::pos2(x_for(3.0), bar_rect.bottom())),
        2.0,
        egui::Color32::from_rgb(48, 128, 72),
    );
    painter.rect_filled(
        egui::Rect::from_min_max(egui::pos2(x_for(3.0), bar_rect.top()), egui::pos2(x_for(8.0), bar_rect.bottom())),
        0.0,
        egui::Color32::from_rgb(168, 140, 36),
    );
    painter.rect_filled(
        egui::Rect::from_min_max(egui::pos2(x_for(8.0), bar_rect.top()), bar_rect.max),
        2.0,
        egui::Color32::from_rgb(156, 52, 52),
    );
    painter.rect_stroke(bar_rect, 2.0, egui::Stroke::new(1.0, PANEL_BORDER));

    let marker_x = x_for(report.angle_deg as f32);
    painter.line_segment(
        [egui::pos2(marker_x, bar_rect.top() - 3.0), egui::pos2(marker_x, bar_rect.bottom() + 3.0)],
        egui::Stroke::new(2.2, color),
    );

    let tick_font = egui::FontId::proportional(9.0);
    for (deg, lbl) in [(0.0, "0°"), (3.0, "3°"), (8.0, "8°"), (15.0, "15°+")] {
        let tx = x_for(deg);
        let align = if deg == 0.0 {
            egui::Align2::LEFT_TOP
        } else if deg >= 15.0 {
            egui::Align2::RIGHT_TOP
        } else {
            egui::Align2::CENTER_TOP
        };
        painter.text(egui::pos2(tx, bar_rect.bottom() + 3.0), align, lbl, tick_font.clone(), AXIS_COLOR);
    }
}

fn draw_vector_preview(ui: &mut egui::Ui, en: bool, report: &Report) {
    let color = status_color(report.status);
    if report.anti_parallel {
        ui.colored_label(
            egui::Color32::LIGHT_RED,
            if en {
                "Anti-parallel directions (~180°)"
            } else {
                "Противоположные направления (~180°)"
            },
        );
    }
    ui.weak(if en {
        "Offline manual draft (not live sensor data; not applied)"
    } else {
        "Офлайн-черновик (не живой датчик; не применяется)"
    });
    ui.horizontal_wrapped(|ui| {
        draw_projection(ui, en, report.front_xy, color);
        ui.add_space(6.0);
        draw_projection(ui, en, report.side_zy, color);
    });
    draw_divergence_scale(ui, report, color);
    ui.small(format!(
        "N ({}): ({:+.3}, {:+.3}, {:+.3})  |  U (IMU): ({:+.3}, {:+.3}, {:+.3})  |  dot {:+.4}",
        if en { "floor" } else { "пол" },
        report.floor_unit[0], report.floor_unit[1], report.floor_unit[2],
        report.imu_unit[0], report.imu_unit[1], report.imu_unit[2],
        report.dot,
    ));
}

pub(crate) fn draw(ui: &mut egui::Ui, en: bool, d: &mut Draft, allowed: bool, floor: Option<Fit>) {
    let allowed = allowed && ui.is_enabled();
    d.reconcile(allowed, floor);
    purge(d, ui.ctx());
    if ui.add_enabled(allowed && floor.is_some(), egui::Button::new(Text::FloorGravityUseFit.get(en))).clicked() {
        d.use_floor(allowed, floor);
    }
    let linked = d.linked();
    if linked.is_some() {
        ui.weak(Text::FloorGravityLinkedHelp.get(en));
    }
    if !manual_measurements_ui::editor(
        ui,
        en,
        &mut d.editor,
        allowed,
        id(),
        Text::FloorGravityHelp,
        Text::FloorGravityFormat,
        Text::FloorGravityConfirm,
        |raw| fit(raw, linked),
    ) {
        return;
    }
    if let Some(result) = d.editor.result {
        match result {
            Ok(r) => {
                let color = status_color(r.status);
                ui.colored_label(
                    color,
                    format!(
                        "{}: {:.3}°",
                        match r.status {
                            Status::Consistent => Text::FloorGravityConsistent,
                            Status::Warning => Text::FloorGravityWarning,
                            Status::Critical => Text::FloorGravityCritical,
                        }
                        .get(en),
                        r.angle_deg
                    ),
                );
                draw_vector_preview(ui, en, &r);
                ui.weak(Text::FloorGravityAdvisory.get(en));
            }
            Err(e) => {
                ui.colored_label(
                    egui::Color32::YELLOW,
                    match e {
                        Rejection::Invalid => Text::FloorGravityInvalid,
                        Rejection::LinkedFloorChanged => Text::FloorGravityLinkedChanged,
                    }
                    .get(en),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_text(shapes: &[egui::epaint::ClippedShape]) -> String {
        let mut out = String::new();
        for s in shapes {
            collect_shape_text(&s.shape, &mut out);
        }
        out
    }

    fn collect_shape_text(shape: &egui::Shape, out: &mut String) {
        match shape {
            egui::Shape::Text(t) => {
                out.push_str(t.galley.text());
                out.push('\n');
            }
            egui::Shape::Vec(v) => {
                for item in v {
                    collect_shape_text(item, out);
                }
            }
            _ => {}
        }
    }

    fn count_arrowheads(shapes: &[egui::epaint::ClippedShape]) -> usize {
        fn walk(shape: &egui::Shape) -> usize {
            match shape {
                egui::Shape::Path(p) if p.closed && p.points.len() == 3 && p.stroke.width == 0.0 => 1,
                egui::Shape::Vec(v) => v.iter().map(walk).sum(),
                _ => 0,
            }
        }
        shapes.iter().map(|s| walk(&s.shape)).sum()
    }

    fn run_frame(d: &mut Draft, en: bool, allowed: bool, floor: Option<Fit>, width: f32) -> (String, usize) {
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 760.0))),
            ..Default::default()
        };
        let out = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                draw(ui, en, d, allowed, floor);
            });
        });
        (collect_text(&out.shapes), count_arrowheads(&out.shapes))
    }

    #[test]
    fn headless_compact_preview_ru_en_and_no_stale_after_revoke() {
        let mut d = Draft::default();
        // No report -> no preview arrows or offline-draft banner.
        let (txt_empty, arrows_empty) = run_frame(&mut d, true, true, None, 320.0);
        assert_eq!(arrows_empty, 0);
        assert!(!txt_empty.contains("Front X-Y"));

        // Valid tilted input (compact 320 px panel, both EN and RU) -> 4 arrowheads (N+U x 2 planes).
        d.editor.open(true);
        d.editor.text = "VRFUSION_FLOOR_GRAVITY_V1\nfloor_normal 0 1 0\nimu_up 0.1 0.995 0.05\n".into();
        d.editor.confirmed = true;
        assert!(d.editor.calculate(true, |raw| fit(raw, None)));
        let (txt_en, arrows_en) = run_frame(&mut d, true, true, None, 320.0);
        assert_eq!(arrows_en, 4);
        assert!(txt_en.contains("Front X-Y") && txt_en.contains("Side Z-Y"));
        assert!(txt_en.contains("Offline manual draft"));
        assert!(txt_en.contains("0°") && txt_en.contains("3°") && txt_en.contains("8°") && txt_en.contains("15°+"));

        let (txt_ru, arrows_ru) = run_frame(&mut d, false, true, None, 320.0);
        assert_eq!(arrows_ru, 4);
        assert!(txt_ru.contains("Фронт X-Y") && txt_ru.contains("Бок Z-Y"));
        assert!(txt_ru.contains("Офлайн-черновик"));

        // Revocation (allowed=false) immediately clears previous draft & draws zero arrows.
        let (txt_revoked, arrows_revoked) = run_frame(&mut d, true, false, None, 320.0);
        assert_eq!(arrows_revoked, 0);
        assert!(d.editor.result.is_none());
        assert!(!txt_revoked.contains("Front X-Y"));
    }

    #[test]
    fn headless_degenerate_and_anti_parallel_never_fabricate_arrows() {
        let mut d = Draft::default();
        d.editor.open(true);
        d.editor.text = "VRFUSION_FLOOR_GRAVITY_V1\nfloor_normal 0 0 1\nimu_up 0 0 -1\n".into();
        d.editor.confirmed = true;
        assert!(d.editor.calculate(true, |raw| fit(raw, None)));
        let (txt, arrows) = run_frame(&mut d, true, true, None, 360.0);
        // Front X-Y is degenerate (0 arrows); Side Z-Y has 2 valid anti-parallel arrows.
        assert_eq!(arrows, 2);
        assert!(txt.contains("Perp. to plane"));
        assert!(txt.contains("Anti-parallel"));

        // Russian degenerate text check.
        let (txt_ru, arrows_ru) = run_frame(&mut d, false, true, None, 360.0);
        assert_eq!(arrows_ru, 2);
        assert!(txt_ru.contains("Перп. плоскости"));
        assert!(txt_ru.contains("Противоположные направления"));

        // Invalid input records Err(Invalid) and renders zero arrows and no stale plot.
        d.editor.text = "bad\n".into();
        d.editor.confirmed = true;
        assert!(d.editor.calculate(true, |raw| fit(raw, None)));
        assert_eq!(d.editor.result, Some(Err(Rejection::Invalid)));
        let (txt_bad, arrows_bad) = run_frame(&mut d, true, true, None, 360.0);
        assert_eq!(arrows_bad, 0);
        assert!(!txt_bad.contains("Front X-Y"));
    }
}
