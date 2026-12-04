//! Eraser tool (BlockSuite `0.27.5` `eraser-tool.ts`): which items one pointer step crosses,
//! and the screen-space trail and target wash drawn while the eraser drags.

use blocksuite_playground_doc::read::ShapeType;
use ui::{
    AnyElement, FillOptions, FillRule, Hsla, PathBuilder, PathStyle, canvas, point, prelude::*, px,
    rgb,
};

use super::{
    EdgelessCamera, SpatialItemInfo, SpatialItemKind, distance_to_segment, rotate_point_around,
};

/// Trail points kept for the preview, newest last.
pub const ERASER_TRAIL_POINTS: usize = 24;
/// Screen width of the trail (`size: 16 / zoom` in world units).
const TRAIL_WIDTH_PX: f32 = 16.0;
/// Weight of the canvas background over a target, so the target shows at `0.3` opacity.
const TARGET_WASH: f32 = 0.7;
const ELLIPSE_SEGMENTS: usize = 32;

type P = (f32, f32);

/// Whether the pointer step `a -> b` crosses `item`. Strokes and connectors match their path
/// within half their width. Other items match the edge of their outline (`linePolygonIntersects`
/// and `getLineIntersections`), so a step that stays inside an item does not erase it.
pub fn eraser_step_hits(item: &SpatialItemInfo, a: P, b: P) -> bool {
    if item.locked || item.kind == SpatialItemKind::Group {
        return false;
    }
    if item.polyline.len() >= 2 {
        let reach = (item.stroke_width * 0.5).max(1.0);
        return item
            .polyline
            .windows(2)
            .any(|seg| segment_distance(a, b, seg[0], seg[1]) <= reach);
    }
    let outline = item_outline(item);
    (0..outline.len()).any(|i| {
        let next = outline[(i + 1) % outline.len()];
        segments_cross(a, b, outline[i], next)
    })
}

/// World-space outline of a box-like item, following its shape type and rotation.
pub(super) fn item_outline(item: &SpatialItemInfo) -> Vec<P> {
    let r = item.rect;
    let (cx, cy) = r.center();
    let local: Vec<P> = match item.shape_type {
        Some(ShapeType::Ellipse) => (0..ELLIPSE_SEGMENTS)
            .map(|i| {
                let t = i as f32 / ELLIPSE_SEGMENTS as f32 * std::f32::consts::TAU;
                (cx + r.w * 0.5 * t.cos(), cy + r.h * 0.5 * t.sin())
            })
            .collect(),
        Some(ShapeType::Diamond) => vec![(cx, r.y), (r.right(), cy), (cx, r.bottom()), (r.x, cy)],
        Some(ShapeType::Triangle) => vec![(cx, r.y), (r.right(), r.bottom()), (r.x, r.bottom())],
        _ => vec![
            (r.x, r.y),
            (r.right(), r.y),
            (r.right(), r.bottom()),
            (r.x, r.bottom()),
        ],
    };
    local
        .into_iter()
        .map(|(x, y)| rotate_point_around(x, y, cx, cy, item.rotate_deg))
        .collect()
}

fn cross(o: P, a: P, b: P) -> f32 {
    (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
}

fn on_segment(p: P, a: P, b: P) -> bool {
    p.0 >= a.0.min(b.0) && p.0 <= a.0.max(b.0) && p.1 >= a.1.min(b.1) && p.1 <= a.1.max(b.1)
}

fn segments_cross(a: P, b: P, c: P, d: P) -> bool {
    let d1 = cross(c, d, a);
    let d2 = cross(c, d, b);
    let d3 = cross(a, b, c);
    let d4 = cross(a, b, d);
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    (d1 == 0.0 && on_segment(a, c, d))
        || (d2 == 0.0 && on_segment(b, c, d))
        || (d3 == 0.0 && on_segment(c, a, b))
        || (d4 == 0.0 && on_segment(d, a, b))
}

fn segment_distance(a: P, b: P, c: P, d: P) -> f32 {
    if segments_cross(a, b, c, d) {
        return 0.0;
    }
    distance_to_segment(a, c, d)
        .min(distance_to_segment(b, c, d))
        .min(distance_to_segment(c, a, b))
        .min(distance_to_segment(d, a, b))
}

/// The eraser trail (`#aaa` at `0.33`) and a canvas-colored wash over every target, in screen
/// space under `edgeless.viewport`. A wash over an outline leaves out the items painted above the
/// target that are no targets themselves, so a frame fades without the shapes on it.
pub(super) fn build_eraser_overlay(
    trail_world: &[P],
    targets: &[String],
    items: &[SpatialItemInfo],
    camera: EdgelessCamera,
    canvas_background: Hsla,
) -> AnyElement {
    let origin = point(px(0.0), px(0.0));
    let project = move |(x, y): P| {
        let p = camera.world_to_screen(point(px(x), px(y)), origin);
        (f32::from(p.x), f32::from(p.y))
    };
    let trail: Vec<P> = trail_world.iter().copied().map(project).collect();
    let washes: Vec<(Vec<Vec<P>>, f32)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| targets.contains(&item.id))
        .map(|(at, item)| {
            if item.polyline.len() >= 2 {
                let width = (item.stroke_width * camera.zoom).max(2.0) + 2.0;
                return (
                    vec![item.polyline.iter().copied().map(project).collect()],
                    width,
                );
            }
            let above = items[at + 1..].iter().filter(|above| {
                above.polyline.len() < 2
                    && above.kind != SpatialItemKind::Group
                    && !targets.contains(&above.id)
                    && above.rect.intersects(item.rect)
            });
            let outlines = std::iter::once(item)
                .chain(above)
                .map(|outlined| item_outline(outlined).into_iter().map(project).collect())
                .collect();
            (outlines, 0.0)
        })
        .collect();
    let wash = canvas_background.opacity(TARGET_WASH);
    let trail_color = Hsla::from(rgb(0xaaaaaa)).opacity(0.33);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at = |(x, y): P| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            for (outlines, width) in &washes {
                let mut path = if *width > 0.0 {
                    PathBuilder::stroke(px(*width))
                } else {
                    PathBuilder::fill().with_style(PathStyle::Fill(
                        FillOptions::default().with_fill_rule(FillRule::EvenOdd),
                    ))
                };
                for points in outlines {
                    let points: Vec<_> = points.iter().copied().map(at).collect();
                    path.add_polygon(&points, *width <= 0.0);
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, wash);
                }
            }
            if let Some((&first, rest)) = trail.split_first()
                && !rest.is_empty()
            {
                let mut path = PathBuilder::stroke(px(TRAIL_WIDTH_PX));
                path.move_to(at(first));
                for &p in rest {
                    path.line_to(at(p));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, trail_color);
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edgeless::WorldRect;

    fn item(kind: SpatialItemKind, shape: Option<ShapeType>, polyline: Vec<P>) -> SpatialItemInfo {
        SpatialItemInfo {
            id: "a".into(),
            kind,
            shape_type: shape,
            surface_id: None,
            rect: WorldRect::new(100.0, 100.0, 100.0, 100.0),
            rotate_deg: 0.0,
            index: "a0".into(),
            scale: 1.0,
            stroke_width: 4.0,
            polyline,
            frame_children: vec![],
            group_children: vec![],
            parent_group_id: None,
            title_pill_rect: None,
            locked: false,
            in_mindmap: false,
        }
    }

    #[test]
    fn eraser_step_hits_outlines_and_paths_but_not_interiors_locks_or_groups() {
        let stroke = vec![(100.0, 300.0), (200.0, 300.0)];
        let cases: &[(SpatialItemInfo, P, P, bool)] = &[
            (
                item(SpatialItemKind::Shape, None, vec![]),
                (90.0, 150.0),
                (110.0, 150.0),
                true,
            ),
            (
                item(SpatialItemKind::Shape, None, vec![]),
                (130.0, 150.0),
                (170.0, 150.0),
                false,
            ),
            (
                item(SpatialItemKind::Note, None, vec![]),
                (150.0, 90.0),
                (150.0, 110.0),
                true,
            ),
            (
                item(SpatialItemKind::Shape, Some(ShapeType::Diamond), vec![]),
                (95.0, 105.0),
                (110.0, 110.0),
                false,
            ),
            (
                item(SpatialItemKind::Shape, Some(ShapeType::Ellipse), vec![]),
                (140.0, 90.0),
                (140.0, 110.0),
                true,
            ),
            (
                item(SpatialItemKind::Brush, None, stroke.clone()),
                (150.0, 290.0),
                (150.0, 310.0),
                true,
            ),
            (
                item(SpatialItemKind::Brush, None, stroke.clone()),
                (150.0, 303.0),
                (160.0, 303.0),
                false,
            ),
            (
                item(SpatialItemKind::Group, None, vec![]),
                (90.0, 150.0),
                (110.0, 150.0),
                false,
            ),
            (
                SpatialItemInfo {
                    locked: true,
                    ..item(SpatialItemKind::Shape, None, vec![])
                },
                (90.0, 150.0),
                (110.0, 150.0),
                false,
            ),
        ];
        for (index, (target, a, b, hit)) in cases.iter().enumerate() {
            assert_eq!(eraser_step_hits(target, *a, *b), *hit, "case {index}");
        }
    }
}
