//! A flat ring with a thin wall keeps its hole (opo-rs#345): the inset of a large rectangle ends
//! 1e-16 away from where it starts, and a region made from it used to be lost.
use geo::{Area, LineString, MultiPolygon, Polygon};
use opo_recipe::joins::difference_exact;

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> MultiPolygon<f64> {
    MultiPolygon::new(vec![Polygon::new(
        LineString::from(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]),
        vec![],
    )])
}

#[test]
fn a_thin_ring_keeps_its_hole() {
    for t in [0.0035, 0.00175, 0.001, 0.0005, 0.0001] {
        let outer = rect(0.0, 0.0, 6.0, 4.0);
        let inner = rect(t, t, 6.0 - t, 4.0 - t);
        let ring = difference_exact(&outer, &inner);
        let want = 24.0 - (6.0 - 2.0 * t) * (4.0 - 2.0 * t);
        assert!(
            (ring.unsigned_area() - want).abs() < 1e-9,
            "t={t}: {} vs {want}",
            ring.unsigned_area()
        );
    }
}

mod recipe {
    use opo_model::TypeDefinition;
    use opo_recipe::exact::Exact;
    use opo_recipe::{Input, NoNesting, run};
    use serde_json::json;

    fn ring_volume(t: f64, join: &str) -> (f64, f64) {
        let a = json!({
            "opo::object": {"id": "opo-format.org/test/ring", "name": "Ring", "version": "0.1.0",
                            "opo": "0.1", "license": "CC0-1.0", "author": "a", "description": "d",
                            "references": []},
            "opo::parameters": [],
            "opo::rules": {"derived": []},
            "opo::slots": [],
            "opo::recipe": [
                {"id": "region", "op": "rectangle", "plane": "xy", "args": {"min": "[0, 0]", "max": "[6, 4]"}},
                {"id": "inner", "op": "offset", "plane": "xy", "args": {
                    "shape": "region", "distance": format!("-{t}"), "join": format!("\"{join}\"")}},
                {"id": "ring", "op": "extrude", "plane": "xy", "args": {
                    "profile": "difference(region, inner)", "from": "0", "to": "0.018"}}
            ],
            "opo::representations": [{"id": "model.medium", "context": "model", "lod": "medium",
                "source": "authored", "ifc": {"context": "Body", "targetView": "MODEL_VIEW"},
                "items": [{"geometry": "ring", "material": "\"steel\""}]}],
            "opo::ifc": {"class": "IfcCovering"}
        });
        let def = TypeDefinition::from_attributes(a.as_object().unwrap()).unwrap();
        let ev = run(&def, &Input::default(), &NoNesting).unwrap();
        let items = ev.items("ring").unwrap();
        let mesh = items
            .iter()
            .filter_map(|g| g.solid())
            .map(|s| s.volume())
            .sum();
        let exact = items
            .iter()
            .filter_map(|g| match &g.exact {
                Some(Exact::Body { body }) => Some(body.volume()),
                _ => None,
            })
            .sum();
        (mesh, exact)
    }

    #[test]
    fn a_thin_ring_from_an_offset_keeps_its_hole() {
        for join in ["mitre", "round"] {
            for t in [0.0035, 0.00175, 0.001, 0.0005] {
                let want = (24.0 - (6.0 - 2.0 * t) * (4.0 - 2.0 * t)) * 0.018;
                let (mesh, exact) = ring_volume(t, join);
                assert!(
                    (mesh - want).abs() < 1e-7,
                    "{join} t={t}: mesh {mesh} vs {want}"
                );
                assert!(
                    (exact - want).abs() < 1e-7,
                    "{join} t={t}: exact {exact} vs {want}"
                );
            }
        }
    }
}
