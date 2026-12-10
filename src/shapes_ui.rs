//! Shape tools shared by the Shapes sidebar and live readings in Measure.
use crate::doc::Doc;
use crate::shapes::{Geometry, Tool};
use egui::{Align2, Color32, Painter, Pos2, Rect, Response, Stroke, Ui, pos2, vec2};
use egui_bench::prelude::*;

pub fn panel(ui: &mut Ui, doc: &mut Doc) {
    section(ui, "draw a region", "thermal image pixels", |ui| {
        let old = doc.shapes.tool;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut doc.shapes.tool, Tool::Rectangle, "Rectangle");
            ui.selectable_value(&mut doc.shapes.tool, Tool::Ellipse, "Ellipse");
            ui.selectable_value(&mut doc.shapes.tool, Tool::Polygon, "Polygon");
            ui.selectable_value(&mut doc.shapes.tool, Tool::Move, "Select / move");
        });
        if old != doc.shapes.tool {
            doc.shapes.cancel();
        }
        hint(
            ui,
            match doc.shapes.tool {
                Tool::Rectangle | Tool::Ellipse => "Drag on the image to draw a shape.",
                Tool::Polygon => "Click vertices, then Finish polygon. Escape cancels.",
                Tool::Move => "Click a shape to select it; drag it to move it.",
            },
        );
        if doc.shapes.tool == Tool::Polygon {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(doc.shapes.draft.len() >= 3, egui::Button::new("Finish polygon"))
                    .clicked()
                {
                    doc.shapes.finish_polygon();
                }
                if ui.button("Cancel drawing").clicked() {
                    doc.shapes.cancel();
                }
            });
        }
        hint(
            ui,
            "Shapes stay at fixed pixel positions between frames; they do not track movement. Opening another file clears them.",
        );
        if doc.video.is_some() {
            hint(
                ui,
                "Drawing or moving pauses playback. Use Measure to analyse a shape over a frame range.",
            );
        }
    });
    readings(ui, doc, true);
}

pub fn readings(ui: &mut Ui, doc: &mut Doc, editable: bool) {
    if doc.shapes.regions.is_empty() {
        hint(ui, "Draw regions in Shapes to see their current-frame statistics here.");
        return;
    }
    ui.add_space(8.0);
    let frame = doc
        .video
        .as_ref()
        .map(|v| format!("frame {}", v.current + 1))
        .unwrap_or_else(|| "current image".into());
    let stats = doc.shapes.stats(&doc.image, doc.revision);
    let mut remove = None;
    let mut renamed = false;
    section(ui, "shape readings", &frame, |ui| {
        for (region, stats) in doc.shapes.regions.iter_mut().zip(stats) {
            ui.push_id(region.id, |ui| {
                ui.separator();
                ui.horizontal(|ui| {
                    let colour = crate::overlay::POINT_COLOURS
                        [(region.id as usize - 1) % crate::overlay::POINT_COLOURS.len()];
                    ui.colored_label(colour, "■");
                    if ui
                        .selectable_label(doc.shapes.selected == Some(region.id), &region.name)
                        .clicked()
                    {
                        doc.shapes.selected = Some(region.id);
                    }
                    if editable && ui.small_button("Delete").clicked() {
                        remove = Some(region.id);
                    }
                });
                if editable {
                    renamed |= ui.text_edit_singleline(&mut region.name).changed();
                }
                if let Some(s) = stats {
                    reading(ui, "mean", doc.unit.reading(s.mean as f32));
                    reading(ui, "median", doc.unit.reading(s.median as f32));
                    reading(ui, "max", doc.unit.reading(s.max.celsius));
                    reading(ui, "min", doc.unit.reading(s.min.celsius));
                    reading(ui, "valid pixels", s.count.to_string());
                } else {
                    hint(ui, "No valid pixels in this shape on this frame.");
                }
            });
        }
    });
    if let Some(id) = remove {
        doc.shapes.regions.retain(|r| r.id != id);
        if doc.shapes.selected == Some(id) {
            doc.shapes.selected = None;
        }
        if doc.measure_shape == Some(id) {
            doc.measure_shape = None;
            doc.measurement.invalidate();
        }
        doc.shapes.cancel();
    }
    if renamed && doc.measure_shape.is_some() {
        doc.measurement.invalidate();
    }
}

fn pause(doc: &mut Doc) {
    if let Some(video) = &mut doc.video {
        video.playing = false;
        video.pending_frame = None;
        video.last_tick = None;
    }
}

pub fn input(ui: &Ui, response: &Response, rect: Rect, viewport: Rect, doc: &mut Doc) {
    if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        doc.shapes.cancel();
        return;
    }
    let size = vec2(doc.image.width as f32, doc.image.height as f32);
    let pixel = |at: Pos2| {
        let p = (at - rect.min) / rect.size() * size;
        pos2(p.x.clamp(0.0, size.x), p.y.clamp(0.0, size.y))
    };
    if response.clicked_by(egui::PointerButton::Primary)
        && let Some(at) =
            response.interact_pointer_pos().filter(|p| rect.contains(*p) && viewport.contains(*p))
    {
        pause(doc);
        let at = pixel(at);
        if doc.shapes.tool == Tool::Polygon {
            doc.shapes.draft.push(at);
        } else if doc.shapes.tool == Tool::Move {
            doc.shapes.selected =
                doc.shapes.regions.iter().rev().find(|r| r.geometry.contains(at)).map(|r| r.id);
        }
    }
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(at) = ui
            .input(|i| i.pointer.press_origin())
            .filter(|p| rect.contains(*p) && viewport.contains(*p))
    {
        pause(doc);
        let at = pixel(at);
        doc.shapes.drag_origin = Some(at);
        if doc.shapes.tool == Tool::Move {
            doc.shapes.selected =
                doc.shapes.regions.iter().rev().find(|r| r.geometry.contains(at)).map(|r| r.id);
            doc.shapes.moving = doc.shapes.selected_region().map(|r| r.geometry.clone());
        }
    }
    if (response.dragged_by(egui::PointerButton::Primary)
        || response.drag_stopped_by(egui::PointerButton::Primary))
        && let (Some(origin), Some(at)) = (doc.shapes.drag_origin, response.interact_pointer_pos())
    {
        let at = pixel(at);
        match doc.shapes.tool {
            Tool::Rectangle | Tool::Ellipse => doc.shapes.draft = vec![origin, at],
            Tool::Move => {
                if let Some(original) = &doc.shapes.moving {
                    let bounds = original.bounds();
                    let delta = at - origin;
                    // Keep the region inside the image, including when it touches an edge.
                    let delta = vec2(
                        delta.x.clamp(-bounds.min.x, (size.x - bounds.max.x).max(-bounds.min.x)),
                        delta.y.clamp(-bounds.min.y, (size.y - bounds.max.y).max(-bounds.min.y)),
                    );
                    let moved = original.translated(delta);
                    if let Some(region) =
                        doc.shapes.regions.iter_mut().find(|r| Some(r.id) == doc.shapes.selected)
                        && region.geometry != moved
                    {
                        region.geometry = moved;
                        if doc.measure_shape == Some(region.id) {
                            doc.measurement.invalidate();
                        }
                    }
                }
            }
            Tool::Polygon => {}
        }
    }
    if response.drag_stopped_by(egui::PointerButton::Primary) {
        if matches!(doc.shapes.tool, Tool::Rectangle | Tool::Ellipse) && doc.shapes.draft.len() == 2
        {
            let bounds = Rect::from_two_pos(doc.shapes.draft[0], doc.shapes.draft[1]);
            let geometry = if doc.shapes.tool == Tool::Ellipse {
                Geometry::Ellipse(bounds)
            } else {
                Geometry::Rectangle(bounds)
            };
            if bounds.width() > 0.0 && bounds.height() > 0.0 {
                doc.shapes.add(geometry);
            }
        }
        if doc.shapes.tool != Tool::Polygon {
            doc.shapes.cancel();
        }
    }
}

fn outline(
    p: &Painter,
    image_rect: Rect,
    image_size: egui::Vec2,
    geometry: &Geometry,
    stroke: Stroke,
) {
    let at = |v: Pos2| image_rect.min + v.to_vec2() / image_size * image_rect.size();
    match geometry {
        Geometry::Rectangle(r) => {
            p.rect_stroke(
                Rect::from_min_max(at(r.min), at(r.max)),
                0.0,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        Geometry::Ellipse(r) => {
            p.add(egui::epaint::EllipseShape::stroke(
                at(r.center()),
                r.size() * 0.5 / image_size * image_rect.size(),
                stroke,
            ));
        }
        Geometry::Polygon(points) => {
            p.add(egui::Shape::closed_line(points.iter().map(|v| at(*v)).collect(), stroke));
        }
    }
}

pub fn paint(p: &Painter, rect: Rect, doc: &Doc) {
    let p = p.with_clip_rect(p.clip_rect().intersect(rect));
    let size = vec2(doc.image.width as f32, doc.image.height as f32);
    for region in &doc.shapes.regions {
        let colour = crate::overlay::POINT_COLOURS
            [(region.id as usize - 1) % crate::overlay::POINT_COLOURS.len()];
        let width = if doc.shapes.selected == Some(region.id) { 2.5 } else { 1.5 };
        outline(&p, rect, size, &region.geometry, Stroke::new(width, colour));
        let anchor = rect.min + region.geometry.bounds().min.to_vec2() / size * rect.size();
        p.text(
            anchor + vec2(3.0, 3.0),
            Align2::LEFT_TOP,
            &region.name,
            egui_bench::theme::figure(doc.label_size),
            colour,
        );
    }
}

pub fn paint_draft(p: &Painter, rect: Rect, doc: &Doc) {
    let size = vec2(doc.image.width as f32, doc.image.height as f32);
    let points = &doc.shapes.draft;
    let stroke = Stroke::new(2.0, Color32::WHITE);
    if matches!(doc.shapes.tool, Tool::Rectangle | Tool::Ellipse) && points.len() == 2 {
        let bounds = Rect::from_two_pos(points[0], points[1]);
        let geometry = if doc.shapes.tool == Tool::Ellipse {
            Geometry::Ellipse(bounds)
        } else {
            Geometry::Rectangle(bounds)
        };
        outline(p, rect, size, &geometry, stroke);
    } else if doc.shapes.tool == Tool::Polygon {
        let at = |v: Pos2| rect.min + v.to_vec2() / size * rect.size();
        p.add(egui::Shape::line(points.iter().map(|v| at(*v)).collect(), stroke));
        for point in points {
            p.circle_filled(at(*point), 3.0, Color32::WHITE);
        }
    }
}
