//! Plans and 3D views of the pinned spec's objects.

use std::path::PathBuf;

use opo_check::{DirResolver, load_type};
use opo_recipe::{Input, run};
use opo_render::{
    HostedInput, Side, SvgOptions, elevation_svg, hosted_plan_svg, model_svg, model_svg_side,
    plan_svg, solid_colour, walls_plan_svg,
};

fn spec_dir() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
}

fn balanced(svg: &str) -> bool {
    svg.starts_with("<?xml")
        && svg.trim_end().ends_with("</svg>")
        && svg.matches("<svg").count() == 1
}

#[test]
fn every_template_draws() {
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    for name in [
        "IfcBeam",
        "IfcBoiler",
        "IfcElementAssembly",
        "IfcMember",
        "IfcPipeFitting",
        "IfcSlab",
        "IfcStair",
        "IfcWall",
    ] {
        let def = load_type(&spec.join("library/templates").join(name)).unwrap();
        let ev = run(&def, &Input::default(), &resolver).unwrap();
        let plan = plan_svg(&def, &ev, "plan.medium", 50.0).unwrap();
        let model = model_svg(&def, &ev, "model.medium").unwrap();
        assert!(balanced(&plan) && balanced(&model), "{name}");
        assert!(
            plan.contains("<path") || plan.contains("<polyline"),
            "{name}: empty plan"
        );
        assert!(model.contains("<image"), "{name}: empty model");
        // Deterministic.
        assert_eq!(plan, plan_svg(&def, &ev, "plan.medium", 50.0).unwrap());
    }
}

#[test]
fn wall_plan_is_hatched_from_its_own_materials() {
    let spec = spec_dir().join("conformance/fixtures");
    let def = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let mut input = Input::default();
    input
        .inputs
        .insert("path".into(), serde_json::json!([[0, 0], [1.2, 0]]));
    let ev = run(&def, &input, &opo_recipe::NoNesting).unwrap();
    let svg = plan_svg(&def, &ev, "plan.medium", 20.0).unwrap();
    assert!(
        svg.contains("<clipPath"),
        "line hatches are clipped to the layers"
    );
    assert!(
        svg.contains("stroke-width=\"0.007\""),
        "cut lines are 0.35 mm at 1:20"
    );
    assert!(plan_svg(&def, &ev, "plan.nonexistent", 50.0).is_err());
}

#[test]
fn door_plan_and_model() {
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let def = load_type(&spec.join("examples/door/single-swing-door")).unwrap();
    let ev = run(&def, &Input::default(), &resolver).unwrap();
    let plan = plan_svg(&def, &ev, "plan.medium", 50.0).unwrap();
    assert!(plan.contains("<clipPath"), "timber hatch in the jambs");
    assert!(
        model_svg(&def, &ev, "model.high")
            .unwrap()
            .contains("<image")
    );
}

#[test]
fn voids_are_not_drawn_in_the_model_view() {
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let mut def = load_type(&spec.join("library/templates/IfcOpeningElement")).unwrap();
    let ev = run(&def, &Input::default(), &resolver).unwrap();
    let with_void = model_svg(&def, &ev, "model.medium").unwrap();
    let mut voids = 0;
    for rep in &mut def.representations {
        for item in rep.items.iter_mut().flatten() {
            if item.role.as_deref() == Some("void") {
                item.role = None;
                voids += 1;
            }
        }
    }
    assert!(voids > 0, "the opening has a void");
    let drawn = model_svg(&def, &ev, "model.medium").unwrap();
    assert!(!with_void.contains("<image"), "the void is not drawn");
    assert!(
        drawn.contains("<image"),
        "the same solid draws without the role"
    );
}

#[test]
fn nested_objects_keep_their_material_colours() {
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let def = load_type(&spec.join("examples/grid/stick-wall")).unwrap();
    let ev = run(&def, &Input::default(), &resolver).unwrap();
    let rep = def.representation("model.medium").unwrap();
    let item = rep
        .items
        .iter()
        .flatten()
        .find(|i| i.geometry == "panels")
        .unwrap();
    let g = &ev.items("panels").unwrap()[0];
    assert_eq!(
        solid_colour(&def, item, &ev, g),
        "#bcd4dc",
        "glass, from the panel object"
    );
}

#[test]
fn door_elevation_has_the_model_and_its_lines() {
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let def = load_type(&spec.join("examples/door/single-swing-door")).unwrap();
    let ev = run(&def, &Input::default(), &resolver).unwrap();
    let bare = elevation_svg(&def, &ev, "model.medium", &SvgOptions::new(50.0)).unwrap();
    assert!(balanced(&bare) && bare.contains("<image"), "front view");
    let drawn = elevation_svg(
        &def,
        &ev,
        "model.medium",
        &SvgOptions::new(50.0).with_overlay("elevation.medium"),
    )
    .unwrap();
    assert!(balanced(&drawn) && drawn.contains("<image"));
    assert!(
        drawn.len() > bare.len(),
        "the elevation lines are drawn over it"
    );
    assert!(
        drawn.contains("stroke-dasharray") && !bare.contains("stroke-dasharray"),
        "the swing indicator is dashed in elevation"
    );
    assert!(
        elevation_svg(
            &def,
            &ev,
            "model.medium",
            &SvgOptions::new(50.0).with_overlay("elevation.none"),
        )
        .is_err()
    );
}

#[test]
fn derived_plan_is_cut_from_the_model() {
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let mut def = load_type(&spec.join("examples/door/single-swing-door")).unwrap();
    let ev = run(&def, &Input::default(), &resolver).unwrap();
    let rep = def
        .representations
        .iter_mut()
        .find(|r| r.id == "plan.medium")
        .unwrap();
    rep.items = None;
    rep.overlay = None;
    rep.source = opo_model::RepresentationSource::Derived;
    rep.derive = Some(opo_model::Derive::new(
        "model.medium",
        opo_model::DeriveMethod::CutOrProject,
    ));
    let svg = plan_svg(&def, &ev, "plan.medium", 50.0).unwrap();
    if let Some(dir) = std::env::var_os("OPO_RENDER_OUT") {
        std::fs::write(PathBuf::from(dir).join("door-derived-plan.svg"), &svg).unwrap();
    }
    assert!(balanced(&svg));
    assert!(svg.contains("fill=\"#ffffff\""), "cut regions");
    assert!(
        svg.contains("stroke-width=\"0.0175\""),
        "cut lines are 0.35 mm at 1:50"
    );
    // At low detail the cut is filled solid (poché).
    let rep = def
        .representations
        .iter_mut()
        .find(|r| r.id == "plan.medium")
        .unwrap();
    rep.lod = opo_model::Lod::Low;
    let low = plan_svg(&def, &ev, "plan.medium", 200.0).unwrap();
    assert!(
        !low.contains("<clipPath") && !low.contains("fill=\"#3c3c3c\""),
        "a timber door frame is outlined, not filled, at low detail"
    );
}

#[test]
fn low_detail_plans_fill_masonry_and_concrete() {
    let spec = spec_dir().join("conformance/fixtures");
    let mut def = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let mut input = Input::default();
    input
        .inputs
        .insert("path".into(), serde_json::json!([[0, 0], [1.2, 0]]));
    let ev = run(&def, &input, &opo_recipe::NoNesting).unwrap();
    let rep = def
        .representations
        .iter_mut()
        .find(|r| r.id == "plan.medium")
        .unwrap();
    rep.items = None;
    rep.overlay = None;
    rep.lod = opo_model::Lod::Low;
    rep.source = opo_model::RepresentationSource::Derived;
    rep.derive = Some(opo_model::Derive::new(
        "model.medium",
        opo_model::DeriveMethod::Cut,
    ));
    let svg = plan_svg(&def, &ev, "plan.medium", 100.0).unwrap();
    assert!(svg.contains("fill=\"#3c3c3c\""), "the wall is filled solid");
}

#[test]
fn part_categories_follow_the_lod_table() {
    // Proposal 0005: finish layers are hidden in a low plan and shown in a medium one; an
    // object exception can show them at low detail.
    let spec = spec_dir().join("conformance/fixtures");
    let mut def = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let mut input = Input::default();
    input
        .inputs
        .insert("path".into(), serde_json::json!([[0, 0], [1.2, 0]]));
    let ev = run(&def, &input, &opo_recipe::NoNesting).unwrap();
    for id in ["model.low", "model.medium"] {
        let m = def.representations.iter_mut().find(|r| r.id == id).unwrap();
        m.lod = if id == "model.low" {
            opo_model::Lod::Low
        } else {
            opo_model::Lod::Medium
        };
        m.items = def_items_with_finish(&m.items);
    }
    let plan = |def: &mut opo_model::TypeDefinition, from: &str, exc| {
        let rep = def
            .representations
            .iter_mut()
            .find(|r| r.id == "plan.medium")
            .unwrap();
        rep.items = None;
        rep.overlay = None;
        rep.source = opo_model::RepresentationSource::Derived;
        rep.derive = Some({
            let mut d = opo_model::Derive::new(from, opo_model::DeriveMethod::Cut);
            d.lod_exceptions = exc;
            d
        });
        plan_svg(def, &ev, "plan.medium", 50.0).unwrap()
    };
    let low = plan(&mut def, "model.low", None);
    let medium = plan(&mut def, "model.medium", None);
    assert!(
        medium.matches("<path").count() > low.matches("<path").count(),
        "the finish layers appear at medium detail"
    );
    let shown = plan(
        &mut def,
        "model.low",
        Some([(opo_model::PartCategory::Finish, opo_model::Visibility::Show)].into()),
    );
    assert_eq!(
        shown.matches("<path").count(),
        medium.matches("<path").count(),
        "an object exception shows them at low detail"
    );
}

/// Two items over the wall template's layer solids, one in the structure category and one in
/// the finish category, so the table has something to hide.
fn def_items_with_finish(
    _items: &Option<Vec<opo_model::RepresentationItem>>,
) -> Option<Vec<opo_model::RepresentationItem>> {
    let item = |cat| {
        opo_model::RepresentationItem::new("layer_solids")
            .with_material("each.material")
            .with_part("Layer")
            .with_category(cat)
    };
    Some(vec![
        item(opo_model::PartCategory::Structure),
        item(opo_model::PartCategory::Finish),
    ])
}

#[test]
fn a_hosted_door_cuts_its_wall() {
    // Proposal 0004: the wall's plan loses the door's void; the door is drawn on its seat.
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let wall = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let mut win = Input::default();
    win.inputs
        .insert("path".into(), serde_json::json!([[-1.5, 0], [1.5, 0]]));
    let wev = run(&wall, &win, &opo_recipe::NoNesting).unwrap();
    let host = opo_recipe::host::provides(&wall, &wev).unwrap();
    let door = load_type(&spec.join("examples/door/single-swing-door")).unwrap();
    let din = Input::new().with_context(opo_recipe::host::hosted_context(&host));
    let dev = run(&door, &din, &resolver).unwrap();
    let regions =
        opo_recipe::host::cut_host_plan(&wall, &wev, "layer_solids", &door, &dev, 0.0, false)
            .unwrap();
    assert!(
        regions.iter().all(|r| r.shape.0.len() == 2),
        "each layer is split in two by the opening"
    );
    let merged =
        opo_recipe::host::cut_host_plan(&wall, &wev, "layer_solids", &door, &dev, 0.0, true)
            .unwrap();
    assert_eq!(merged.len(), 1, "at low detail the wall is one region");
    let svg = hosted_plan_svg(
        &HostedInput::new(&wall, &wev, &door, &dev, "plan.medium"),
        &SvgOptions::new(50.0),
    )
    .unwrap();
    if let Some(dir) = std::env::var_os("OPO_RENDER_OUT") {
        std::fs::write(PathBuf::from(dir).join("wall-with-door.svg"), &svg).unwrap();
    }
    assert!(balanced(&svg) && svg.contains("<g transform=\"translate(0 "));
}

#[test]
fn a_hosted_door_shows_in_elevation_section_and_3d() {
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let wall = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let mut win = Input::default();
    win.inputs
        .insert("path".into(), serde_json::json!([[-1.5, 0], [1.5, 0]]));
    let wev = run(&wall, &win, &opo_recipe::NoNesting).unwrap();
    let host = opo_recipe::host::provides(&wall, &wev).unwrap();
    let door = load_type(&spec.join("examples/door/single-swing-door")).unwrap();
    let din = Input::new().with_context(opo_recipe::host::hosted_context(&host));
    let dev = run(&door, &din, &resolver).unwrap();
    let parts = opo_recipe::host::hosted_model(
        &wall,
        &wev,
        "layer_solids",
        &door,
        &dev,
        "model.medium",
        0.0,
        false,
        None,
    )
    .unwrap();
    let host_parts = parts.iter().filter(|p| p.from_host).count();
    assert_eq!(
        host_parts, 1,
        "the wall is one closed solid (decision 0028)"
    );
    assert!(parts.iter().any(|p| !p.from_host), "the door's solids");
    for v in [
        opo_render::HostedView::Model,
        opo_render::HostedView::Elevation,
        opo_render::HostedView::Section,
    ] {
        let svg = opo_render::hosted_view_svg(
            &HostedInput::new(&wall, &wev, &door, &dev, "model.medium"),
            v,
            &SvgOptions::new(50.0),
        )
        .unwrap();
        assert!(balanced(&svg), "{v:?}");
        if v == opo_render::HostedView::Section {
            assert!(
                svg.contains("fill=\"#ffffff\""),
                "cut regions in the section"
            );
        } else {
            assert!(svg.contains("<image"), "{v:?} is shaded");
        }
    }
}

#[test]
fn the_lines_beyond_a_section_are_those_of_the_wall_as_one_solid() {
    // Layers are a hatch on the cut (decision 0028): beyond it the jamb of an opening is one
    // plain face, with no line where two layers of the wall meet.
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let wall = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let mut win = Input::default();
    win.inputs
        .insert("path".into(), serde_json::json!([[-1.5, 0], [1.5, 0]]));
    let wev = run(&wall, &win, &opo_recipe::NoNesting).unwrap();
    let host = opo_recipe::host::provides(&wall, &wev).unwrap();
    let door = load_type(&spec.join("examples/door/single-swing-door")).unwrap();
    let din = Input::new().with_context(opo_recipe::host::hosted_context(&host));
    let dev = run(&door, &din, &resolver).unwrap();
    let section = |step: &str| {
        let svg = opo_render::hosted_view_svg(
            &HostedInput::new(&wall, &wev, &door, &dev, "model.medium").with_layer_step(step),
            opo_render::HostedView::Section,
            &SvgOptions::new(50.0),
        )
        .unwrap();
        // The paths that are not closed are the lines beyond the cut.
        svg.split("<path d=\"")
            .skip(1)
            .filter_map(|t| t.split('"').next())
            .filter(|d| !d.contains('Z'))
            .collect::<Vec<_>>()
            .join("|")
    };
    let lines = section("layer_solids");
    let mut xs: Vec<i64> = Vec::new();
    for seg in lines.split('M').skip(1) {
        let nums: Vec<f64> = seg
            .split(['L', ' '])
            .filter_map(|v| v.parse().ok())
            .collect();
        if let [x0, _, x1, _] = nums[..] {
            if (x0 - x1).abs() < 1e-9 {
                xs.push((x0 * 1e4).round() as i64);
            }
        }
    }
    xs.sort();
    xs.dedup();
    assert!(!xs.is_empty(), "there are lines beyond the cut");
    // The template wall's layers meet at 0.1 m either side of its path.
    assert!(
        !xs.contains(&1000) && !xs.contains(&-1000),
        "no line where two layers of the wall meet: {xs:?}"
    );
}

#[test]
fn a_door_flipped_on_y_cuts_the_wall_as_the_unflipped_one_does() {
    // opo-rs#319: the drawing path seated a flipped door's void on the wrong side, so most
    // of its opening was not cut. A through opening takes the same volume out either way.
    // With OPO_LIBRARY_BUILD (the library's build folder) the library's brick cavity wall and
    // single swing door are used: that door seats off the wall's location line.
    let lib = std::env::var_os("OPO_LIBRARY_BUILD").map(PathBuf::from);
    let spec = spec_dir().join("conformance/fixtures");
    let root = lib.clone().unwrap_or_else(|| spec.clone());
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: root.clone(),
    };
    let (wall_dir, door_dir) = if lib.is_some() {
        (
            "library/objects/wall-brick-cavity",
            "library/objects/door-single-swing",
        )
    } else {
        (
            "library/templates/IfcWall",
            "examples/door/single-swing-door",
        )
    };
    let wall = load_type(&root.join(wall_dir)).unwrap();
    let mut win = Input::default();
    win.inputs
        .insert("path".into(), serde_json::json!([[-1.5, 0], [1.5, 0]]));
    let wev = run(&wall, &win, &resolver).unwrap();
    let host = opo_recipe::host::provides(&wall, &wev).unwrap();
    let door = load_type(&root.join(door_dir)).unwrap();
    let host_volume = |flip: Option<serde_json::Value>| {
        let mut values = serde_json::Map::new();
        if let Some(f) = flip {
            values.insert("flip".into(), f);
        }
        let input = Input::new()
            .with_context(opo_recipe::host::hosted_context_for(&door, &values, &host))
            .with_values(values);
        let dev = run(&door, &input, &resolver).unwrap();
        let parts = opo_recipe::host::hosted_model(
            &wall,
            &wev,
            "layer_solids",
            &door,
            &dev,
            "model.medium",
            0.0,
            false,
            None,
        )
        .unwrap();
        parts
            .iter()
            .filter(|p| p.from_host)
            .map(|p| p.solid.volume())
            .sum::<f64>()
    };
    let plain = host_volume(None);
    for flip in [
        serde_json::json!({"y": "back"}),
        serde_json::json!({"x": "right", "y": "back"}),
    ] {
        let flipped = host_volume(Some(flip.clone()));
        assert!(
            (flipped - plain).abs() < 1e-6 * plain,
            "{flip}: {flipped} against {plain}"
        );
    }
}

#[test]
fn joined_walls_draw_as_one_outline() {
    // Decision 0026: an L corner, a T and a crossing drawn together.
    let spec = spec_dir().join("conformance/fixtures");
    let wall = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let paths = [
        serde_json::json!([[0, 0], [4, 0]]),
        serde_json::json!([[4, 0], [4, 3]]),
        serde_json::json!([[2, 0], [2, 3]]),
    ];
    let evs: Vec<_> = paths
        .iter()
        .map(|p| {
            let mut i = Input::default();
            i.inputs.insert("path".into(), p.clone());
            run(&wall, &i, &opo_recipe::NoNesting).unwrap()
        })
        .collect();
    let refs: Vec<_> = evs.iter().map(|e| (&wall, e)).collect();
    for lod in [opo_model::Lod::Low, opo_model::Lod::Medium] {
        let svg = walls_plan_svg(&refs, lod, 50.0).unwrap();
        if let Some(dir) = std::env::var_os("OPO_RENDER_OUT") {
            std::fs::write(PathBuf::from(dir).join(format!("walls-{lod:?}.svg")), &svg).unwrap();
        }
        assert!(balanced(&svg));
        if lod == opo_model::Lod::Low {
            assert!(svg.contains("fill=\"#3c3c3c\""), "one solid fill");
        }
    }
}

#[test]
fn a_scene_places_doors_in_joined_walls() {
    // Proposal 0004 in a scene: a door in a wall that runs towards +y is cut out of the
    // joined walls and drawn turned to its wall.
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let wall = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let evs: Vec<_> = [
        serde_json::json!([[0, 0], [4, 0]]),
        serde_json::json!([[4, 0], [4, 3]]),
    ]
    .iter()
    .map(|p| {
        let mut i = Input::default();
        i.inputs.insert("path".into(), p.clone());
        run(&wall, &i, &opo_recipe::NoNesting).unwrap()
    })
    .collect();
    let host = opo_recipe::host::provides(&wall, &evs[1]).unwrap();
    let door = load_type(&spec.join("examples/door/single-swing-door")).unwrap();
    let din = Input::new().with_context(opo_recipe::host::hosted_context(&host));
    let dev = run(&door, &din, &resolver).unwrap();
    let walls: Vec<_> = evs.iter().map(|e| (&wall, e)).collect();
    let bare = walls_plan_svg(&walls, opo_model::Lod::Medium, 50.0).unwrap();
    let placed = [opo_render::PlacedObject::new(&door, &dev, 1, 1.5)];
    let svg = opo_render::scene_plan_svg(&walls, &placed, opo_model::Lod::Medium, 50.0).unwrap();
    if let Some(dir) = std::env::var_os("OPO_RENDER_OUT") {
        std::fs::write(PathBuf::from(dir).join("scene.svg"), &svg).unwrap();
    }
    assert!(balanced(&svg));
    assert!(
        svg.contains("rotate(-90)"),
        "the door is turned to its wall"
    );
    assert!(svg.len() > bare.len(), "the door is drawn");
    assert!(svg.contains("scale(1 1)"), "drawn as it is");
    // Hinged on the right and swinging to the back: the door's plan is mirrored both ways.
    let mut values = serde_json::Map::new();
    values.insert(
        "flip".into(),
        serde_json::json!({"x": "right", "y": "back"}),
    );
    let fin = Input::new()
        .with_context(opo_recipe::host::hosted_context_for(&door, &values, &host))
        .with_values(values);
    let fev = run(&door, &fin, &resolver).unwrap();
    let flipped = [opo_render::PlacedObject::new(
        placed[0].def,
        &fev,
        placed[0].wall,
        placed[0].at,
    )];
    let svg = opo_render::scene_plan_svg(&walls, &flipped, opo_model::Lod::Medium, 50.0).unwrap();
    assert!(svg.contains("scale(-1 -1)"), "mirrored for its flips");
    let missing = opo_render::PlacedObject::new(placed[0].def, placed[0].ev, 7, placed[0].at);
    assert!(opo_render::scene_plan_svg(&walls, &[missing], opo_model::Lod::Low, 50.0).is_err());
}

#[test]
fn the_back_side_is_a_different_view_and_front_is_the_default() {
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let def = load_type(&spec.join("library/templates/IfcStair")).unwrap();
    let ev = run(&def, &Input::default(), &resolver).unwrap();
    let front = model_svg(&def, &ev, "model.medium").unwrap();
    assert_eq!(
        front,
        model_svg_side(&def, &ev, "model.medium", Side::Front).unwrap()
    );
    let back = model_svg_side(&def, &ev, "model.medium", Side::Back).unwrap();
    assert!(back.contains("<image"));
    assert_ne!(front, back);
    let e_front = elevation_svg(&def, &ev, "model.medium", &SvgOptions::new(50.0)).unwrap();
    let e_back = elevation_svg(
        &def,
        &ev,
        "model.medium",
        &SvgOptions::new(50.0).with_side(Side::Back),
    )
    .unwrap();
    assert_ne!(e_front, e_back);
}

#[test]
fn a_derived_plan_may_set_its_own_cut_height() {
    // Proposal 0056: `derive.cut_height` replaces the view's cut height for that plan.
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format/".into(),
        root: spec.clone(),
    };
    let _ = resolver;
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let mut def = load_type(&spec.join("examples/door/single-swing-door")).unwrap();
    let ev = run(&def, &Input::default(), &resolver).unwrap();
    let rep = def
        .representations
        .iter_mut()
        .find(|r| r.id == "plan.medium")
        .unwrap();
    rep.items = None;
    rep.overlay = None;
    rep.source = opo_model::RepresentationSource::Derived;
    rep.derive = Some(opo_model::Derive::new(
        "model.medium",
        opo_model::DeriveMethod::CutOrProject,
    ));
    let plain = plan_svg(&def, &ev, "plan.medium", 50.0).unwrap();
    let set = |def: &mut opo_model::TypeDefinition, e: Option<&str>| {
        let rep = def
            .representations
            .iter_mut()
            .find(|r| r.id == "plan.medium")
            .unwrap();
        rep.derive.as_mut().unwrap().cut_height = e.map(String::from);
    };
    set(&mut def, Some("view.cut_height"));
    assert_eq!(
        plain,
        plan_svg(&def, &ev, "plan.medium", 50.0).unwrap(),
        "the view's own height gives the same drawing"
    );
    set(&mut def, Some("0.05"));
    let low = plan_svg(&def, &ev, "plan.medium", 50.0).unwrap();
    assert_ne!(plain, low, "a lower cut draws a different plan");
    set(&mut def, Some("no_such_name"));
    assert_eq!(
        plain,
        plan_svg(&def, &ev, "plan.medium", 50.0).unwrap(),
        "an expression that gives no number falls back to the view's height"
    );
}

#[test]
fn the_plan_of_a_floor_draws_what_lies_under_a_slab_dashed() {
    // Proposal 0057: an object's `plan_above` is drawn whole; under a slab its lines are dashed,
    // seen through the slab's opening they stay solid.
    let spec = spec_dir().join("conformance/fixtures");
    let resolver = DirResolver {
        prefix: "opo-format.org/".into(),
        root: spec.clone(),
    };
    let slab = load_type(&spec.join("library/templates/IfcSlab")).unwrap();
    let input = |b: serde_json::Value| Input::new().with_inputs(serde_json::from_value(b).unwrap());
    let floor = run(
        &slab,
        &input(serde_json::json!({
            "boundary": [[0.0, 0.0], [6.0, 0.0], [6.0, 4.0], [0.0, 4.0]],
            "holes": [[[1.0, 1.0], [2.0, 1.0], [2.0, 3.0], [1.0, 3.0]]]
        })),
        &resolver,
    )
    .unwrap();
    // A second slab stands for the object: it gets a `plan_above` of its own.
    let mut thing = slab.clone();
    let mut rep = thing
        .representations
        .iter()
        .find(|r| r.id == "model.medium")
        .unwrap()
        .clone();
    rep.id = "plan_above.medium".into();
    rep.context = opo_model::Context::PlanAbove;
    rep.source = opo_model::RepresentationSource::Derived;
    rep.items = None;
    rep.overlay = None;
    rep.derive = Some(opo_model::Derive::new(
        "model.medium",
        opo_model::DeriveMethod::Project,
    ));
    thing.representations.push(rep);
    let mk = |t: &opo_model::TypeDefinition| {
        run(
            t,
            &input(serde_json::json!({
                "boundary": [[0.0, 0.0], [3.0, 0.0], [3.0, 1.0], [0.0, 1.0]]
            })),
            &resolver,
        )
        .unwrap()
    };
    let plain = mk(&slab);
    let ev = mk(&thing);
    let at = |t: &opo_model::TypeDefinition, e: &opo_recipe::Evaluation, x: f64| {
        let objects = [opo_render::FloorObject {
            def: t,
            ev: e,
            at: [x, 1.5],
            angle: 0.0,
        }];
        opo_render::floor_plan_above_svg(
            &[(&slab, &floor)],
            &objects,
            0.0,
            opo_model::Lod::Medium,
            50.0,
        )
    };
    // Without a `plan_above` the error names it.
    let err = at(&slab, &plain, 0.0).unwrap_err().to_string();
    assert!(err.contains("plan_above.medium"), "{err}");
    let svg = at(&thing, &ev, 0.0).unwrap();
    assert!(balanced(&svg));
    assert!(
        svg.contains("stroke-dasharray"),
        "the part under the slab is dashed"
    );
}

#[test]
fn svg_options_default_and_choose_the_section_plane() {
    let o = SvgOptions::new(50.0);
    assert_eq!(
        (o.scale, o.side, o.axis, o.at),
        (50.0, Side::Front, 'x', 0.0)
    );
    assert_eq!(o.overlay, None);
    let o = o
        .with_side(Side::Back)
        .with_overlay("e")
        .with_section('y', 1.5);
    assert_eq!((o.side, o.axis, o.at), (Side::Back, 'y', 1.5));
    assert_eq!(o.overlay.as_deref(), Some("e"));

    let spec = spec_dir().join("conformance/fixtures");
    let wall = load_type(&spec.join("library/templates/IfcWall")).unwrap();
    let mut win = Input::default();
    win.inputs
        .insert("path".into(), serde_json::json!([[-1.5, 0], [1.5, 0]]));
    let wev = run(&wall, &win, &opo_recipe::NoNesting).unwrap();
    // Across the wall (x = 0) and along it (y = 0) are different drawings.
    let across = opo_render::section_svg(
        &wall,
        &wev,
        "model.medium",
        &SvgOptions::new(50.0).with_section('x', 0.0),
    )
    .unwrap();
    let along = opo_render::section_svg(
        &wall,
        &wev,
        "model.medium",
        &SvgOptions::new(50.0).with_section('y', 0.0),
    )
    .unwrap();
    assert!(balanced(&across) && balanced(&along));
    assert_ne!(across, along);
}
