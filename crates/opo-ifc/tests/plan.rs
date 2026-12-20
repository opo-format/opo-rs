//! A room of four walls with two doors, one flipped, written as IFC (opo-rs#70).

use std::path::PathBuf;

use opo_engine::{Library, Placement};
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The room's file, written twice to show it is the same.
fn room(options: &opo_ifc::Options) -> (String, String) {
    let lib = Library::new(&fixtures());
    let wall = lib
        .load(&fixtures().join("library/templates/IfcWall"))
        .unwrap();
    let door = lib
        .load(&fixtures().join("examples/door/single-swing-door"))
        .unwrap();
    let none = Map::new();
    let corners = [[0, 0], [5, 0], [5, 4], [0, 4], [0, 0]];
    let walls: Vec<_> = corners
        .windows(2)
        .map(|c| {
            wall.evaluate_in(
                &lib,
                &none,
                &map(json!({"path": [c[0], c[1]]})),
                None,
                &options.context,
            )
            .unwrap()
        })
        .collect();
    let host = |i: usize| walls[i].provides().unwrap();
    let a = door
        .evaluate_in(&lib, &none, &none, Some(&host(0)), &options.context)
        .unwrap();
    let flip = map(json!({"flip": {"x": "right", "y": "back"}}));
    let b = door
        .evaluate_in(&lib, &flip, &none, Some(&host(1)), &options.context)
        .unwrap();
    let refs: Vec<_> = walls.iter().collect();
    let placed = [Placement::new(&a, 0, 1.5), Placement::new(&b, 1, 2.0)];
    (
        opo_ifc::write(&refs, &placed, options).unwrap(),
        opo_ifc::write(&refs, &placed, options).unwrap(),
    )
}

fn count(f: &str, entity: &str) -> usize {
    f.matches(&format!("={entity}(")).count()
}

#[test]
fn plan_symbols_and_outlines_are_written_as_plan_representations() {
    let options = opo_ifc::Options::default();
    let (f, _) = room(&options);
    if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
        std::fs::write(PathBuf::from(dir).join("plan.ifc"), &f).unwrap();
    }
    // One 2D plan context with its two subcontexts, listed by the project.
    assert_eq!(count(&f, "IFCGEOMETRICREPRESENTATIONCONTEXT"), 2);
    assert!(f.contains("IFCGEOMETRICREPRESENTATIONCONTEXT($,'Plan',2,"));
    assert_eq!(
        count(&f, "IFCGEOMETRICREPRESENTATIONSUBCONTEXT"),
        3,
        "Body, Annotation and FootPrint"
    );
    assert!(f.contains("IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Annotation','Plan',*,*,*,*,"));
    assert!(f.contains(",.PLAN_VIEW.,$);"));
    let project = f.lines().find(|l| l.contains("=IFCPROJECT(")).unwrap();
    assert!(project.contains(",(#3,#"), "{project}");
    // The doors' swing and opening lines are annotations; the walls' layers are outlines.
    assert!(f.contains("'Annotation','Annotation2D'"));
    assert!(f.contains("'FootPrint','Curve2D'"));
    // Every product shape keeps its body first.
    for l in f
        .lines()
        .filter(|l| l.contains("=IFCPRODUCTDEFINITIONSHAPE("))
    {
        let first = l
            .split(",(#")
            .nth(1)
            .and_then(|r| r.split([',', ')']).next());
        let rep = f
            .lines()
            .find(|x| x.starts_with(&format!("#{}=", first.unwrap())))
            .unwrap();
        assert!(rep.contains("'Body'"), "{l} -> {rep}");
    }
}
