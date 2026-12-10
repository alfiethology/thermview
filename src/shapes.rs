//! Persistent regions in thermal-image pixel coordinates (pixel centres are sampled).
use crate::image::{Spot, ThermalImage};
use egui::{Pos2, Rect, pos2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Rectangle,
    Ellipse,
    Polygon,
    Move,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Rectangle(Rect),
    Ellipse(Rect),
    Polygon(Vec<Pos2>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub id: u32,
    pub name: String,
    pub geometry: Geometry,
}

#[derive(Clone, Debug)]
pub struct RegionStats {
    pub count: usize,
    pub mean: f64,
    pub median: f64,
    pub min: Spot,
    pub max: Spot,
}

#[derive(Default)]
pub struct Shapes {
    pub regions: Vec<Region>,
    pub selected: Option<u32>,
    pub tool: Tool,
    pub draft: Vec<Pos2>,
    pub drag_origin: Option<Pos2>,
    pub moving: Option<Geometry>,
    next_id: u32,
    // Statistics are independent of palette, zoom and display units.
    cache: Vec<(u32, u64, Geometry, Option<RegionStats>)>,
}

impl Shapes {
    pub fn add(&mut self, geometry: Geometry) {
        self.next_id += 1;
        let id = self.next_id;
        self.regions.push(Region { id, name: format!("Shape {id}"), geometry });
        self.selected = Some(id);
    }

    pub fn cancel(&mut self) {
        self.draft.clear();
        self.drag_origin = None;
        self.moving = None;
    }

    pub fn finish_polygon(&mut self) {
        if self.draft.len() >= 3 {
            let points = std::mem::take(&mut self.draft);
            self.add(Geometry::Polygon(points));
        }
    }

    pub fn selected_region(&self) -> Option<&Region> {
        self.regions.iter().find(|s| Some(s.id) == self.selected)
    }

    pub fn stats(&mut self, image: &ThermalImage, revision: u64) -> Vec<Option<RegionStats>> {
        self.cache.retain(|(id, ..)| self.regions.iter().any(|r| r.id == *id));
        self.regions
            .iter()
            .map(|region| {
                if let Some((_, _, _, value)) = self.cache.iter().find(|(id, rev, geometry, _)| {
                    *id == region.id && *rev == revision && *geometry == region.geometry
                }) {
                    return value.clone();
                }
                let value = region.geometry.statistics(image);
                self.cache.retain(|(id, ..)| *id != region.id);
                self.cache.push((region.id, revision, region.geometry.clone(), value.clone()));
                value
            })
            .collect()
    }
}

impl Geometry {
    pub fn bounds(&self) -> Rect {
        match self {
            Self::Rectangle(r) | Self::Ellipse(r) => *r,
            Self::Polygon(points) => Rect::from_points(points),
        }
    }

    pub fn translated(&self, delta: egui::Vec2) -> Self {
        match self {
            Self::Rectangle(r) => Self::Rectangle(r.translate(delta)),
            Self::Ellipse(r) => Self::Ellipse(r.translate(delta)),
            Self::Polygon(points) => Self::Polygon(points.iter().map(|p| *p + delta).collect()),
        }
    }

    pub fn contains(&self, point: Pos2) -> bool {
        match self {
            Self::Rectangle(r) => r.contains(point),
            Self::Ellipse(r) => {
                let radii = r.size() * 0.5;
                if radii.x <= 0.0 || radii.y <= 0.0 {
                    return false;
                }
                let d = (point - r.center()) / radii;
                d.length_sq() <= 1.0
            }
            Self::Polygon(points) => {
                let mut inside = false;
                for (a, b) in points.iter().zip(points.iter().cycle().skip(1)).take(points.len()) {
                    let edge = *b - *a;
                    let d = point - *a;
                    // Include centres exactly on the polygon boundary.
                    if (edge.x * d.y - edge.y * d.x).abs() <= 1e-5
                        && d.dot(edge) >= 0.0
                        && d.dot(edge) <= edge.length_sq()
                        && edge.length_sq() > 0.0
                    {
                        return true;
                    }
                    if (a.y > point.y) != (b.y > point.y)
                        && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
                    {
                        inside = !inside;
                    }
                }
                inside
            }
        }
    }

    pub fn samples<'a>(&'a self, image: &'a ThermalImage) -> impl Iterator<Item = Spot> + 'a {
        let bounds = self.bounds();
        let x0 = (bounds.min.x.floor().max(0.0) as usize).min(image.width);
        let y0 = (bounds.min.y.floor().max(0.0) as usize).min(image.height);
        let x1 = (bounds.max.x.ceil().max(0.0) as usize).min(image.width);
        let y1 = (bounds.max.y.ceil().max(0.0) as usize).min(image.height);
        (y0..y1).flat_map(move |y| {
            (x0..x1).filter_map(move |x| {
                let celsius = image.at(x, y)?;
                (celsius.is_finite()
                    && celsius > -273.1
                    && self.contains(pos2(x as f32 + 0.5, y as f32 + 0.5)))
                .then_some(Spot { x, y, celsius })
            })
        })
    }

    pub fn statistics(&self, image: &ThermalImage) -> Option<RegionStats> {
        let mut values: Vec<_> = self.samples(image).collect();
        if values.is_empty() {
            return None;
        }
        let count = values.len();
        let mean = values.iter().map(|s| s.celsius as f64).sum::<f64>() / count as f64;
        let min = *values.iter().min_by(|a, b| a.celsius.total_cmp(&b.celsius)).unwrap();
        let max = *values.iter().max_by(|a, b| a.celsius.total_cmp(&b.celsius)).unwrap();
        let middle = count / 2;
        values.select_nth_unstable_by(middle, |a, b| a.celsius.total_cmp(&b.celsius));
        let upper = values[middle].celsius as f64;
        let median = if count % 2 == 0 {
            let lower = values[..middle].iter().map(|s| s.celsius).max_by(f32::total_cmp).unwrap();
            (lower as f64 + upper) / 2.0
        } else {
            upper
        };
        Some(RegionStats { count, mean, median, min, max })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Format;

    #[test]
    fn region_statistics_use_pixel_centres_and_ignore_invalid_values() {
        let image = ThermalImage::new(
            Format::FlirCsq,
            3,
            2,
            vec![10.0, 30.0, 999.0, 20.0, f32::NAN, -273.15],
        );
        let region = Geometry::Rectangle(Rect::from_min_max(pos2(0.0, 0.0), pos2(2.0, 2.0)));
        let s = region.statistics(&image).unwrap();
        assert_eq!((s.count, s.mean, s.median), (3, 20.0, 20.0));
        assert_eq!((s.min.celsius, s.max.celsius), (10.0, 30.0));
        let even = Geometry::Rectangle(Rect::from_min_max(pos2(0.0, 0.0), pos2(2.0, 1.0)));
        assert_eq!(even.statistics(&image).unwrap().median, 20.0);
        assert!(region.translated(egui::vec2(10.0, 0.0)).statistics(&image).is_none());
    }

    #[test]
    fn ellipse_and_concave_polygon_masks() {
        let ellipse = Geometry::Ellipse(Rect::from_min_max(pos2(0.0, 0.0), pos2(4.0, 2.0)));
        assert!(ellipse.contains(pos2(2.0, 1.0)));
        assert!(!ellipse.contains(pos2(0.1, 0.1)));
        let polygon = Geometry::Polygon(vec![
            pos2(0.0, 0.0),
            pos2(3.0, 0.0),
            pos2(3.0, 1.0),
            pos2(1.0, 1.0),
            pos2(1.0, 3.0),
            pos2(0.0, 3.0),
        ]);
        assert!(polygon.contains(pos2(0.5, 2.5)));
        assert!(!polygon.contains(pos2(2.5, 2.5)));
        assert!(polygon.contains(pos2(1.0, 2.0)));
    }

    #[test]
    fn statistics_refresh_on_frame_or_geometry_changes_without_losing_shapes() {
        let mut shapes = Shapes::default();
        shapes.add(Geometry::Rectangle(Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))));
        let first = ThermalImage::new(Format::FlirCsq, 2, 1, vec![10.0, 30.0]);
        let next = ThermalImage::new(Format::FlirCsq, 2, 1, vec![20.0, 40.0]);
        assert_eq!(shapes.stats(&first, 0)[0].as_ref().unwrap().mean, 10.0);
        assert_eq!(shapes.stats(&next, 1)[0].as_ref().unwrap().mean, 20.0);
        shapes.regions[0].geometry = shapes.regions[0].geometry.translated(egui::vec2(1.0, 0.0));
        assert_eq!(shapes.stats(&next, 1)[0].as_ref().unwrap().mean, 40.0);
        assert_eq!(shapes.regions.len(), 1);
    }
}
