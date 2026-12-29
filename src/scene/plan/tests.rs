//! Placement rules on tiny box models, so no test needs a downloaded file.
use super::{
    Choices, Library, NANTES, conformity, dressing,
    format::{Axis, Plan},
    furniture,
    layout::{Cell, Layout},
    load_plan_rooms, validate, views,
};
use crate::{
    camera::Camera,
    geometry::Ray,
    scene::{Scene, preset},
};
use glam::{Vec2, Vec3};
use std::path::{Path, PathBuf};

/// A 4 x 3 m room; a passage in the bottom wall opens on a corridor.
fn room_text(furniture: &str) -> String {
    format!(
        r#"{{
        "name": "Test room", "units": "meters", "ceiling_height": 2.5,
        "source": {{"author": "test", "project": "test", "url": "", "pages": [], "status": "test", "assumptions": ["test"]}},
        "rooms": [{{"name": "Room", "source_area": 12.0, "label": [2.0, 1.5]}},
                  {{"name": "Corridor", "source_area": 4.0, "label": [1.0, 3.6]}}],
        "clear_zones": [{{"name": "Corridor", "min": [0.0, 3.15], "max": [4.0, 4.05]}}],
        "camera": {{"from": [1.0, 1.5, 1.0], "target": [3.0, 1.0, 2.0], "fov": 60.0}},
        "walls": [
            {{"name": "Top", "start": [-0.1, -0.05], "end": [4.1, -0.05], "thickness": 0.1}},
            {{"name": "Bottom", "start": [-0.1, 3.05], "end": [4.1, 3.05], "thickness": 0.1,
              "openings": [{{"name": "Door", "kind": "passage", "offset": 2.6, "width": 0.8, "bottom": 0.0, "top": 2.1}}]}},
            {{"name": "Left", "start": [-0.05, 0.0], "end": [-0.05, 4.2], "thickness": 0.1}},
            {{"name": "Right", "start": [4.05, 0.0], "end": [4.05, 4.2], "thickness": 0.1}},
            {{"name": "Far", "start": [-0.1, 4.15], "end": [4.1, 4.15], "thickness": 0.1}}
        ],
        "furniture": [{furniture}]
    }}"#
    )
}

fn room(furniture: &str) -> Plan {
    Plan::parse(&room_text(furniture)).unwrap()
}

/// Models are deliberately simple: a cube, a four-legged table and a hollow case.
fn library() -> Library {
    let v = Vec3::new;
    let leg = |x: f32, z: f32| (v(x - 0.03, 0.0, z - 0.03), v(x + 0.03, 0.7, z + 0.03));
    Library::boxes(&[
        ("cube", &[(v(-0.25, 0.0, -0.25), v(0.25, 0.5, 0.25))]),
        ("small", &[(v(-0.05, 0.0, -0.05), v(0.05, 0.1, 0.05))]),
        (
            "table",
            &[
                (v(-0.6, 0.7, -0.4), v(0.6, 0.74, 0.4)),
                leg(-0.55, -0.35),
                leg(0.55, -0.35),
                leg(-0.55, 0.35),
                leg(0.55, 0.35),
            ],
        ),
    ])
}

/// The full error text, or an empty string when the plan is accepted.
fn check(furniture: &str) -> String {
    check_text(&room_text(furniture), &mut library())
}

fn check_text(text: &str, library: &mut Library) -> String {
    let mut check = || {
        let plan = Plan::parse(text)?;
        let layout = Layout::new(&plan)?;
        let placed = furniture::place(&mut empty(), &plan, library, &mut Vec::new())?;
        validate::plan(&plan, &layout, &placed)
    };
    check().map_or_else(|e: anyhow::Error| format!("{e:#}"), |_| String::new())
}

fn empty() -> Scene {
    Scene::empty(Camera::new(Vec3::ZERO, Vec3::X, 50.0, 1.0, 0.0, 1.0))
}

fn assert_error(furniture: &str, expected: &[&str]) {
    let error = check(furniture);
    for part in expected {
        assert!(error.contains(part), "expected {part:?} in {error:?}");
    }
}

#[test]
fn sensible_layout_is_accepted() {
    // Against a wall, tucked under a table, on a table, and on a wall.
    assert_eq!(
        check(
            r#"{"id": "Box", "model": "cube", "position": [0.25, 0.25]},
               {"id": "Table", "model": "table", "position": [2.0, 1.2]},
               {"id": "Stool", "model": "cube", "position": [2.0, 1.4]},
               {"id": "Cup", "model": "small", "position": [2.0, 1.2], "support": {"on": "Table"}},
               {"id": "Shelf", "model": "small", "position": [3.95, 1.5], "support": "wall", "elevation": 1.4}"#
        ),
        ""
    );
}

#[test]
fn item_inside_a_wall_is_named() {
    assert_error(
        r#"{"id": "Box", "model": "cube", "position": [0.2, 1.0]}"#,
        &["\"Box\"", "wall \"Left\""],
    );
    // One centimetre of contact is tolerated, two are not.
    assert_eq!(
        check(r#"{"id": "Box", "model": "cube", "position": [0.242, 1.0]}"#),
        ""
    );
    assert_ne!(
        check(r#"{"id": "Box", "model": "cube", "position": [0.23, 1.0]}"#),
        ""
    );
}

#[test]
fn overlapping_items_are_named_unless_declared() {
    let pair = |support: &str| {
        format!(
            r#"{{"id": "Cabinet", "model": "cube", "position": [1.0, 1.0]}},
               {{"id": "Sink", "model": "small", "position": [1.0, 1.0], "elevation": 0.45{support}}}"#
        )
    };
    assert_error(
        &pair(r#", "support": "wall""#),
        &["\"Cabinet\" and \"Sink\" occupy the same space"],
    );
    assert_eq!(check(&pair(r#", "support": {"within": "Cabinet"}"#)), "");
    // Fully swallowed items cross no surface but are still found.
    assert_error(
        r#"{"id": "Cabinet", "model": "cube", "position": [1.0, 1.0]},
           {"id": "Lost", "model": "small", "position": [1.0, 1.0]}"#,
        &["\"Cabinet\" and \"Lost\" occupy the same space"],
    );
}

#[test]
fn blocked_door_and_clear_zone_are_named() {
    assert_error(
        r#"{"id": "Box", "model": "cube", "position": [2.9, 2.7]}"#,
        &["\"Box\" blocks opening \"Door\""],
    );
    assert_error(
        r#"{"id": "Box", "model": "cube", "position": [1.0, 3.6]}"#,
        &["\"Box\" blocks clear zone \"Corridor\""],
    );
}

#[test]
fn item_outside_the_floor_is_named() {
    assert_error(
        r#"{"id": "Box", "model": "cube", "position": [6.0, 1.0]}"#,
        &["\"Box\"", "outside"],
    );
}

#[test]
fn unknown_model_and_support_are_named() {
    assert_error(
        r#"{"id": "Box", "model": "sofa", "position": [1.0, 1.0]}"#,
        &["\"Box\"", "unknown model \"sofa\""],
    );
    assert_error(
        r#"{"id": "Cup", "model": "small", "position": [1.0, 1.0], "support": {"on": "Table"}}"#,
        &["\"Cup\"", "support \"Table\" does not exist"],
    );
}

#[test]
fn unprepared_model_names_the_command() {
    let mut library = Library::file("absent", ".runtime/assets/plan/absent/absent.obj");
    let plan = room(r#"{"id": "Box", "model": "absent", "position": [1.0, 1.0]}"#);
    let error = furniture::place(&mut empty(), &plan, &mut library, &mut Vec::new())
        .err()
        .unwrap();
    let error = format!("{error:#}");
    assert!(
        error.contains("\"Box\"") && error.contains("prepare-plan-models.py"),
        "{error}"
    );
}

#[test]
fn floating_items_are_named() {
    assert_error(
        r#"{"id": "Box", "model": "cube", "position": [1.0, 1.0], "elevation": 0.2}"#,
        &["\"Box\" floats 0.200 m above the floor"],
    );
    assert_error(
        r#"{"id": "Table", "model": "table", "position": [2.0, 1.2]},
           {"id": "Cup", "model": "small", "position": [2.0, 1.2], "support": {"on": "Table"}, "elevation": 0.8}"#,
        &["\"Cup\" is 0.060 m from the surface of \"Table\""],
    );
    assert_error(
        r#"{"id": "Shelf", "model": "small", "position": [2.0, 1.2], "support": "wall", "elevation": 1.4}"#,
        &["\"Shelf\" is wall-mounted but touches no wall"],
    );
}

#[test]
fn plan_mistakes_are_rejected_before_building() {
    let good = room_text(r#"{"id": "Box", "model": "cube", "position": [1.0, 1.0]}"#);
    assert!(Plan::parse(&good).is_ok());
    for (from, to, expected) in [
        ("\"passage\"", "\"portal\"", "unknown variant"),
        ("\"offset\": 2.6", "\"offset\": 3.6", "Door"),
        ("\"id\": \"Box\"", "\"id\": \"\"", "Furniture id"),
        ("\"model\"", "\"modle\"", "unknown field"),
        (
            "\"model\": \"cube\"",
            "\"support\": \"wall\", \"model\": \"cube\"",
            "Box: a wall-mounted item needs an elevation",
        ),
    ] {
        let text = good.replacen(from, to, 1);
        let error = format!("{:#}", Plan::parse(&text).err().unwrap());
        assert!(error.contains(expected), "{expected:?} not in {error:?}");
    }
}

#[test]
fn nantes_source_annotations_are_retained() {
    let plan = Plan::parse(NANTES).unwrap();
    assert_eq!(plan.ceiling_height, 2.5);
    assert_eq!(plan.rooms.len(), 6);
    assert!((plan.rooms.iter().map(|r| r.source_area).sum::<f32>() - 71.1).abs() < 0.001);
}

#[test]
fn overlapping_or_out_of_wall_openings_are_rejected() {
    let plan: serde_json::Value = serde_json::from_str(NANTES).unwrap();
    let wall = plan["walls"]
        .as_array()
        .unwrap()
        .iter()
        .position(|w| w["openings"].as_array().is_some_and(|o| o.len() > 1))
        .unwrap();
    let first = &plan["walls"][wall]["openings"][0];
    let inside_first = first["offset"].as_f64().unwrap() + 0.5 * first["width"].as_f64().unwrap();
    for offset in [inside_first, 20.0] {
        let mut plan = plan.clone();
        plan["walls"][wall]["openings"][1]["offset"] = offset.into();
        assert!(Plan::parse(&plan.to_string()).is_err(), "{offset}");
    }
}

/// A plan with a drawing: a dimension line across the room, and one across the passage.
fn drawn_room(room_length: f32, furniture: &str) -> String {
    let drawing = format!(
        r#""drawing": {{"dimensions": [
            {{"text": "400", "length": {room_length}, "at": [1.0, 1.0], "axis": "x"}},
            {{"text": "80", "length": 0.8, "at": [2.9, 3.05], "axis": "x"}}
        ]}}, "rooms""#
    );
    room_text(furniture).replacen("\"rooms\"", &drawing, 1)
}

#[test]
fn built_dimensions_must_match_the_drawing() {
    assert_eq!(check_text(&drawn_room(4.0, ""), &mut library()), "");
    assert_eq!(check_text(&drawn_room(4.01, ""), &mut library()), "");
    let error = check_text(&drawn_room(4.05, ""), &mut library());
    assert!(
        error.contains("says 400") && error.contains("4.000 m"),
        "{error}"
    );
}

#[test]
fn built_areas_must_match_the_annotations() {
    let wrong = room_text("").replacen("12.0", "13.5", 1);
    let error = check_text(&wrong, &mut library());
    assert!(
        error.contains("\"Room\": 12.00 m2 built, 13.50 m2 written"),
        "{error}"
    );
    let explained = wrong.replacen("13.5,", "13.5, \"area_note\": \"includes the closet\",", 1);
    assert_eq!(check_text(&explained, &mut library()), "");
}

#[test]
fn furniture_must_match_its_drawn_outline() {
    let item = |extra: &str| {
        let item = format!(r#"{{"id": "Box", "model": "cube", "position": [1.0, 1.0]{extra}}}"#);
        check_text(&drawn_room(4.0, &item), &mut library())
    };
    // Anything on the floor of a drawn plan must be measured, or explained.
    assert!(item("").contains("no `drawn` size"));
    assert_eq!(item(r#", "substitution": "staging""#), "");
    assert_eq!(item(r#", "drawn": [0.5, 0.52]"#), "");
    assert!(item(r#", "drawn": [0.9, 0.5]"#).contains("0.50 x 0.50 m, drawn 0.90 x 0.50 m"));
}

#[test]
fn made_to_measure_models_take_the_drawn_size() {
    let mut library = library().made_to_measure("table", 0.1);
    let item = r#"{"id": "Table", "model": "table", "position": [2.0, 1.2], "drawn": [1.6, 0.8]}"#;
    let plan = Plan::parse(&drawn_room(4.0, item)).unwrap();
    let placed = furniture::place(&mut empty(), &plan, &mut library, &mut Vec::new()).unwrap();
    assert!((placed[0].size.x - 1.6).abs() < 1e-5);
    // Legs move apart but keep their section.
    let leg = placed[0]
        .primitives
        .iter()
        .flat_map(validate::vertices)
        .filter(|v| v.y < 0.01 && v.x < 2.0 && v.z < 1.2)
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v.x), hi.max(v.x))
        });
    assert!((leg.1 - leg.0 - 0.06).abs() < 1e-4, "{leg:?}");
}

#[test]
fn a_door_needs_room_to_swing() {
    let door = |hinge: &str, swing: &str| {
        let kind = format!(r#""door", "hinge": "{hinge}", "swing": "{swing}""#);
        room_text(r#"{"id": "Box", "model": "cube", "position": [2.3, 2.7]}"#).replacen(
            "\"passage\"",
            &kind,
            1,
        )
    };
    let plan = Plan::parse(&door("start", "left")).unwrap();
    let swings = conformity::door_swings(&plan);
    assert!(!swings.is_empty());
    // One of the two sides opens over the corridor, whose free zone it may cross.
    let into_room = |swing: &str| {
        let plan = Plan::parse(&door("start", swing)).unwrap();
        conformity::door_swings(&plan)
            .iter()
            .all(|(_, lo, _)| lo.y < 3.0)
    };
    assert_ne!(into_room("left"), into_room("right"));
}

/// The dressing goes by the names of real models, here replaced by boxes of their sizes.
#[test]
fn dressing_adds_only_what_fits() {
    let v = Vec3::new;
    let flat = |x: f32, y: f32, z: f32| (v(-x * 0.5, 0.0, -z * 0.5), v(x * 0.5, y, z * 0.5));
    let library = || {
        Library::boxes(&[
            ("vimle-sofa-3", &[flat(2.0, 0.8, 0.9)]),
            ("stockholm-coffee-table", &[flat(0.8, 0.38, 0.8)]),
            ("bronden-rug-200", &[flat(1.6, 0.007, 2.4)]),
            ("light-switch", &[flat(0.08, 0.08, 0.015)]),
            ("wall-socket-double", &[flat(0.08, 0.13, 0.015)]),
            ("picture-cyanotype-50x70", &[flat(0.52, 0.72, 0.03)]),
            ("books-stack-design", &[flat(0.3, 0.17, 0.25)]),
            ("plant-ficus", &[flat(0.7, 1.3, 0.7)]),
        ])
    };
    let text = room_text(
        r#"{"id": "Sofa", "model": "vimle-sofa-3", "position": [1.2, 0.46]},
           {"id": "Table", "model": "stockholm-coffee-table", "position": [1.2, 1.6]}"#,
    )
    .replacen(
        "\"passage\"",
        r#""door", "hinge": "start", "swing": "left""#,
        1,
    );
    let plan = Plan::parse(&text).unwrap();
    let layout = Layout::new(&plan).unwrap();
    let mut library = library();
    let given = furniture::place(&mut empty(), &plan, &mut library, &mut Vec::new()).unwrap();
    let count = given.len();
    let (placed, _) = dressing::dress(&mut empty(), &plan, &layout, &mut library, given).unwrap();
    // The whole room still passes every rule of the plan.
    validate::plan(&plan, &layout, &placed).unwrap();
    let find = |model: &str| placed[count..].iter().find(|p| p.item.model == model);
    // The switch is beside the handle, not behind the hinges.
    let switch = find("light-switch").unwrap();
    assert!(switch.lo.x > 3.4 && (1.0..1.1).contains(&switch.lo.y));
    // The picture hangs above the sofa and the books lie on the table.
    let picture = find("picture-cyanotype-50x70").unwrap();
    assert!(picture.lo.y > placed[0].hi.y && (picture.item.position.x - 1.2).abs() < 0.01);
    assert!((find("books-stack-design").unwrap().lo.y - 0.38).abs() < 1e-3);
    assert!(find("wall-socket-double").is_some() && find("bronden-rug-200").is_some());
    // Models that are not prepared are simply left out.
    assert!(find("wall-clock").is_none());
}

#[test]
fn a_corridor_is_photographed_along_its_middle() {
    let layout = Layout::new(&room("")).unwrap();
    let bonus = |room, x, y, ahead| views::down_corridor(&layout, room, Vec2::new(x, y), ahead);
    let middle = bonus(1, 0.5, 3.6, Vec2::X);
    assert!(middle > bonus(1, 0.5, 3.4, Vec2::X) && bonus(1, 0.5, 3.4, Vec2::X) > 0.0);
    // Longer ahead is better; across the corridor or in a wide room there is nothing to gain.
    assert!(middle > bonus(1, 1.4, 3.6, Vec2::X));
    assert_eq!(bonus(1, 0.5, 3.6, Vec2::Y), 0.0);
    assert_eq!(bonus(0, 0.5, 1.5, Vec2::X), 0.0);
}

#[test]
fn layout_separates_rooms_and_measures_them() {
    let plan = Plan::parse(&room_text("")).unwrap();
    let layout = Layout::new(&plan).unwrap();
    assert!((layout.area(0) - 12.0).abs() < 1e-3);
    assert!((layout.area(1) - 4.0).abs() < 1e-3);
    assert_eq!(layout.at(Vec2::new(1.0, 1.0)), Cell::Room(0));
    assert_eq!(layout.at(Vec2::new(-3.0, 1.0)), Cell::Outside);
    let across = layout
        .clear_length(Vec2::new(1.0, 1.0), Axis::Z, 1.4)
        .unwrap();
    assert!((across - 3.0).abs() < 1e-4);
    // Two labels in one room mean that a wall or a separation line is missing.
    let merged = room_text("").replacen("[1.0, 3.6]", "[1.0, 2.6]", 1);
    assert!(Layout::new(&Plan::parse(&merged).unwrap()).is_err());
}

/// The preset without furniture needs no prepared model, and its hall is free.
#[test]
fn empty_nantes_hall_contains_no_geometry() {
    let scene = preset("nantes-apartment-empty", 1.0).unwrap();
    assert_hall_is_free(&scene);
}

fn assert_hall_is_free(scene: &Scene) {
    let (lo, hi) = (Vec3::new(0.6, 0.1, 3.12), Vec3::new(6.2, 2.3, 4.0));
    let inside = scene
        .primitives
        .iter()
        .filter(|p| p.info[0] == 0)
        .find(|p| validate::triangle_in_box(validate::vertices(p), lo, hi));
    assert!(inside.is_none(), "{:?}", inside.map(validate::vertices));
    // And someone standing in the middle has the floor below and the ceiling above.
    for x in [1.0, 2.5, 4.0, 5.5] {
        let origin = Vec3::new(x, 1.2, 3.56);
        for (direction, height) in [(Vec3::NEG_Y, 0.0), (Vec3::Y, 2.5)] {
            let hit = scene
                .intersect(Ray { origin, direction }, 5.0, false)
                .unwrap();
            assert!((hit.p.y - height).abs() < 0.01, "{x} {}", hit.p.y);
        }
    }
}

#[test]
fn tracked_plans_only_use_manifest_models() {
    let library = Library::tracked().unwrap();
    for path in plans() {
        let plan = Plan::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!plan.furniture.is_empty());
        for item in &plan.furniture {
            assert!(
                library.contains(&item.model),
                "{}: {}",
                path.display(),
                item.model
            );
        }
    }
}

/// Loading compares both plans with their sources and runs every placement rule on the
/// real models. Each room then gets a viewpoint that stands inside it, or in its doorway.
#[test]
#[ignore = "needs the models prepared by scripts/prepare-plan-models.py"]
fn tracked_plans_are_furnished_and_photographed() {
    for path in plans() {
        let plan = Plan::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let layout = Layout::new(&plan).unwrap();
        let (scene, views) = load_plan_rooms(&path, 1.5, &Choices::default()).unwrap();
        if path.ends_with("nantes-apartment.plan.json") {
            assert_hall_is_free(&scene);
        }
        assert_eq!(views.len(), plan.rooms.len());
        for (id, view) in views.iter().enumerate() {
            let [x, _, z, _] = view.camera.origin;
            let near = [(0.0, 0.0), (0.2, 0.0), (-0.2, 0.0), (0.0, 0.2), (0.0, -0.2)];
            assert!(
                near.iter()
                    .any(|(dx, dz)| { layout.at(Vec2::new(x + dx, z + dz)) == Cell::Room(id) }),
                "{}: {x} {z}",
                view.room
            );
        }
    }
}

/// The published drawing has more than thirty dimensions; all of them must be built.
#[test]
fn nantes_agrees_with_its_drawing() {
    let plan = Plan::parse(NANTES).unwrap();
    let report = conformity::geometry(&plan, &Layout::new(&plan).unwrap());
    assert_eq!(report.problems, Vec::<String>::new());
    assert!(report.verified.len() >= 30 + plan.rooms.len());
}

fn plans() -> [PathBuf; 2] {
    let scenes = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes");
    [
        scenes.join("nantes-apartment.plan.json"),
        scenes.join("example-one-bedroom.plan.json"),
    ]
}
