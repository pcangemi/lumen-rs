//! Compare what was built with what the source drawing says. A plan that loads agrees with
//! every dimension, area and outline copied from its drawing, or states why it does not.
use super::{
    format::{Axis, Hinge, OpeningKind, Plan, Support},
    furniture::Placed,
    layout::Layout,
};
use glam::Vec2;

/// Printed dimensions are rounded to the centimetre and add up along a chain.
const LENGTH_TOLERANCE: f32 = 0.015;
/// Drawn outlines carry the width of a pen line on each side.
const OUTLINE_TOLERANCE: f32 = 0.04;

#[derive(Default)]
pub(super) struct Conformity {
    /// Differences that stop loading.
    pub problems: Vec<String>,
    /// Differences that the plan declares and explains.
    pub declared: Vec<String>,
    /// Checks made and passed.
    pub verified: Vec<String>,
}

pub(super) fn geometry(plan: &Plan, layout: &Layout) -> Conformity {
    let mut result = Conformity::default();
    if plan.drawing.is_none() {
        result
            .declared
            .push("No `drawing` section: only room areas were compared with a source".into());
    }
    for d in plan.drawing.iter().flat_map(|d| &d.dimensions) {
        let axis = match d.axis {
            Axis::X => "horizontal",
            Axis::Z => "vertical",
        };
        match layout.clear_length(d.at, d.axis, d.height) {
            Some(built) if (built - d.length).abs() <= LENGTH_TOLERANCE => {
                result
                    .verified
                    .push(format!("{axis} {}: {built:.3} m", d.text));
            }
            Some(built) => result.problems.push(format!(
                "the drawing says {} for the {axis} dimension at {}, the plan builds {built:.3} m \
                 instead of {:.3} m",
                d.text, d.at, d.length
            )),
            None => result.problems.push(format!(
                "the {axis} dimension {} at {} is not between two walls",
                d.text, d.at
            )),
        }
    }
    for flight in &plan.links.flights {
        result.verified.push(flight.describe());
    }
    for (id, room) in plan.rooms.iter().enumerate() {
        let built = layout
            .counts(plan, id)
            .into_iter()
            .min_by(|a, b| {
                let far = |area: &f32| (area - room.source_area).abs();
                far(a).total_cmp(&far(b))
            })
            .unwrap_or_default();
        let text = format!(
            "{:?}: {built:.2} m2 built, {:.2} m2 written",
            room.name, room.source_area
        );
        // Written areas are rounded, and may leave out small recesses.
        if (built - room.source_area).abs() <= (0.04 * room.source_area).max(0.25) {
            result.verified.push(text);
        } else if let Some(note) = &room.area_note {
            result.declared.push(format!("{text} ({note})"));
        } else {
            result.problems.push(format!(
                "{text}. Correct the walls, or explain with `area_note`"
            ));
        }
    }
    result
}

pub(super) fn furniture(plan: &Plan, placed: &[Placed], result: &mut Conformity) {
    for p in placed {
        let id = &p.item.id;
        if p.item.arranged {
            continue;
        }
        let Some(drawn) = p.item.drawn else {
            // Accessories are staging. Anything standing on the floor of a drawn plan
            // must come from the drawing, or say that it does not.
            if plan.drawing.is_some() {
                match &p.item.substitution {
                    Some(reason) => result
                        .declared
                        .push(format!("{id:?} is not drawn: {reason}")),
                    None if p.item.support == Support::Floor => {
                        result.problems.push(format!(
                            "{id:?} stands on the floor but has no `drawn` size. Measure it on the \
                             drawing, or explain its presence with `substitution`"
                        ));
                    }
                    None => {}
                }
            }
            continue;
        };
        let size = Vec2::new(p.size.x, p.size.z);
        let text = format!(
            "{id:?}: {:.2} x {:.2} m, drawn {:.2} x {:.2} m",
            size.x, size.y, drawn.x, drawn.y
        );
        if (size - drawn).abs().max_element() <= OUTLINE_TOLERANCE {
            result.verified.push(text);
        } else if let Some(reason) = &p.item.substitution {
            result.declared.push(format!("{text} ({reason})"));
        } else {
            result.problems.push(format!(
                "{text}. Choose a model of that size, or explain with `substitution`"
            ));
        }
    }
}

/// Plan boxes swept by a door leaf, from closed to fully open.
pub(super) fn door_swings(plan: &Plan) -> Vec<(String, Vec2, Vec2)> {
    const STEPS: usize = 8;
    let mut boxes = Vec::new();
    for wall in &plan.walls {
        for o in &wall.openings {
            let side = match (o.kind, o.swing) {
                (OpeningKind::Door | OpeningKind::Entrance, Some(side)) => side,
                _ => continue,
            };
            let from_hinge = |d: f32| match o.hinge {
                Hinge::Start => o.offset + d,
                Hinge::End => o.offset + o.width - d,
            };
            let face = side.sign() * wall.thickness * 0.5;
            for step in 0..STEPS {
                let (near, far) = (
                    o.width * step as f32 / STEPS as f32,
                    o.width * (step + 1) as f32 / STEPS as f32,
                );
                let reach = (o.width * o.width - far * far).max(0.0).sqrt();
                if reach < 0.02 {
                    continue;
                }
                let a = wall.point(from_hinge(near), 0.0, face);
                let b = wall.point(from_hinge(far), 0.0, face + side.sign() * reach);
                let (a, b) = (Vec2::new(a.x, a.z), Vec2::new(b.x, b.z));
                boxes.push((
                    format!("the swing of door {:?}", o.name),
                    a.min(b),
                    a.max(b),
                ));
            }
        }
    }
    boxes
}
