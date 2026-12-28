//! The highest and the lowest height of a host's top surface under a hosted object
//! (proposal 0075): the conformance cases of `hosted/top-range.json`, and what follows from
//! them.

use std::path::PathBuf;

use opo_engine::{Context, Evaluated, Library, Object};
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-9, "{got} vs {want}");
}

fn near_in(id: &str, got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-9, "{id}: {got} vs {want}");
}

fn roof<'a>(lib: &Library, o: &'a Object, case: &str) -> Evaluated<'a> {
    o.evaluate(lib, &map(json!({"case": case})), &Map::new(), None)
        .unwrap()
}

fn derived(ev: &Evaluated, name: &str) -> f64 {
    ev.value(name).unwrap().as_f64().unwrap()
}

#[test]
fn the_conformance_cases_of_the_highest_and_lowest_surface() {
    let file = fixtures().join("../hosted/top-range.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let dir = file.parent().unwrap();
    let lib = Library::new(&fixtures());
    let host = lib.load(&dir.join(doc["host"].as_str().unwrap())).unwrap();
    let kerb = lib
        .load(&dir.join(doc["object"].as_str().unwrap()))
        .unwrap();
    // What the roof gives, with no object placed: only `top`, `bottom`, `thickness`.
    let plain = roof(&lib, &host, "ridge");
    let provided = plain.provides().unwrap();
    for (k, v) in doc["provides"].as_object().unwrap() {
        near(provided[k].as_f64().unwrap(), v.as_f64().unwrap());
    }
    assert!(!provided.contains_key("top_max") && !provided.contains_key("top_min"));
    for case in doc["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let o = &case["object"];
        let at = [o["at"][0].as_f64().unwrap(), o["at"][1].as_f64().unwrap()];
        let angle = o["angle"].as_f64().unwrap_or(0.0);
        let values = map(o["values"].clone());
        let ev = if case["no_host"].as_bool().unwrap_or(false) {
            kerb.evaluate(&lib, &values, &Map::new(), None)
        } else {
            let h = roof(
                &lib,
                &host,
                case["host_values"]["case"].as_str().unwrap_or("ridge"),
            );
            kerb.evaluate_over(
                &lib,
                &values,
                &Map::new(),
                &h,
                &h.provides().unwrap(),
                at,
                angle,
                &Context::default(),
            )
        };
        let want = &case["expected"];
        if want["error"].as_bool().unwrap_or(false) {
            let e = ev.err().unwrap_or_else(|| panic!("{id}: not refused"));
            assert!(e.to_string().contains("top_max"), "{id}: {e}");
            continue;
        }
        let ev = ev.unwrap_or_else(|e| panic!("{id}: {e}"));
        near_in(
            id,
            derived(&ev, "surface_max"),
            want["top_max"].as_f64().unwrap(),
        );
        near_in(
            id,
            derived(&ev, "surface_min"),
            want["top_min"].as_f64().unwrap(),
        );
        near_in(
            id,
            derived(&ev, "kerb_top"),
            want["kerb_top"].as_f64().unwrap(),
        );
    }
}

#[test]
fn an_object_that_reads_neither_value_is_evaluated_as_before() {
    let lib = Library::new(&fixtures());
    let host = lib
        .load(&fixtures().join("examples/hosted/falls-roof"))
        .unwrap();
    let kerb = lib
        .load(&fixtures().join("examples/hosted/roof-kerb"))
        .unwrap();
    let terminal = lib
        .load(&fixtures().join("examples/hosted/ceiling-terminal"))
        .unwrap();
    assert!(kerb.reads_top_range());
    assert!(!terminal.reads_top_range());
    let h = roof(&lib, &host, "ridge");
    let hp = h.provides().unwrap();
    let plain = terminal
        .evaluate(&lib, &Map::new(), &Map::new(), Some(&hp))
        .unwrap();
    let over = terminal
        .evaluate_over(
            &lib,
            &Map::new(),
            &Map::new(),
            &h,
            &hp,
            [1.0, 0.2],
            0.0,
            &Context::default(),
        )
        .unwrap();
    assert_eq!(
        plain.value("underside").unwrap(),
        over.value("underside").unwrap()
    );
    assert_eq!(
        plain.value("cut_top").unwrap(),
        over.value("cut_top").unwrap()
    );
}

#[test]
fn the_footprint_is_the_outline_of_the_void_in_the_world() {
    let lib = Library::new(&fixtures());
    let kerb = lib
        .load(&fixtures().join("examples/hosted/roof-kerb"))
        .unwrap();
    let ev = kerb.evaluate(&lib, &Map::new(), &Map::new(), None).unwrap();
    use opo_recipe::Area;
    let f = ev.footprint_at([1.0, 0.2], 90.0).unwrap();
    // 1.2 x 0.9 m turned by 90 degrees about (1, 0.2): x from 0.55 to 1.45, y from -0.4 to 0.8.
    near(f.unsigned_area(), 1.2 * 0.9);
    let xs: Vec<f64> = f
        .iter()
        .flat_map(|p| p.exterior().coords().map(|c| c.x))
        .collect();
    let ys: Vec<f64> = f
        .iter()
        .flat_map(|p| p.exterior().coords().map(|c| c.y))
        .collect();
    near(xs.iter().cloned().fold(f64::MAX, f64::min), 0.55);
    near(xs.iter().cloned().fold(f64::MIN, f64::max), 1.45);
    near(ys.iter().cloned().fold(f64::MAX, f64::min), -0.4);
    near(ys.iter().cloned().fold(f64::MIN, f64::max), 0.8);
}

#[test]
fn a_point_footprint_reads_the_surface_where_it_stands() {
    // The roof, and a point of the plan 0.5 m from the ridge: 0.4 - 0.02 x 0.5 = 0.39.
    let lib = Library::new(&fixtures());
    let host = lib
        .load(&fixtures().join("examples/hosted/falls-roof"))
        .unwrap();
    let h = roof(&lib, &host, "ridge");
    use opo_recipe::{LineString, MultiPolygon, Polygon};
    let e = 1e-6;
    let at = |x: f64, y: f64| {
        MultiPolygon(vec![Polygon::new(
            LineString::from(vec![
                (x - e, y - e),
                (x + e, y - e),
                (x + e, y + e),
                (x - e, y + e),
                (x - e, y - e),
            ]),
            vec![],
        )])
    };
    let [lo, hi] = h.top_range_over(&at(2.0, 0.5)).unwrap().unwrap();
    assert!(
        (lo - 0.39).abs() < 1e-6 && (hi - 0.39).abs() < 1e-6,
        "{lo} {hi}"
    );
    assert_eq!(h.top_range_over(&at(9.0, 9.0)).unwrap(), None);
}

#[test]
fn a_host_that_gives_no_top_gives_no_values() {
    let lib = Library::new(&fixtures());
    let host = lib
        .load(&fixtures().join("examples/hosted/falls-roof"))
        .unwrap();
    let kerb = lib
        .load(&fixtures().join("examples/hosted/roof-kerb"))
        .unwrap();
    let h = roof(&lib, &host, "ridge");
    let ev = kerb
        .evaluate_over(
            &lib,
            &Map::new(),
            &Map::new(),
            &h,
            &Map::new(),
            [1.0, 0.2],
            0.0,
            &Context::default(),
        )
        .unwrap();
    near(derived(&ev, "surface_max"), 0.0);
    near(derived(&ev, "kerb_top"), 0.15);
}
