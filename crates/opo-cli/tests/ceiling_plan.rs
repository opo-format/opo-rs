//! `opo scene --view ceiling`: the reflected ceiling plan lies exactly over the floor plan
//! (proposal 0049): every object at the same x and the same y, nothing mirrored.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn opo() -> Command {
    Command::new(env!("CARGO_BIN_EXE_opo"))
}

fn fixtures() -> PathBuf {
    std::env::var_os("OPO_SPEC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../opo-spec"))
        .join("conformance/fixtures")
}

/// The conformance fixtures, when this checkout of the standard has the ones these tests use
/// (an older `opo-spec` does not): otherwise the test is skipped with a message.
fn fixtures_ready() -> Option<PathBuf> {
    let root = fixtures();
    if root.join("examples/hosted/ceiling-terminal").exists() {
        return Some(root);
    }
    // On CI (the variable `CI` is set) a missing fixture is a failure, never a skip.
    assert!(
        std::env::var_os("CI").is_none(),
        "no hosted ceiling fixtures in {}: the opo-spec checkout is too old",
        root.display()
    );
    eprintln!("skipped: no hosted ceiling fixtures in {}", root.display());
    None
}

/// The built library next to this repository (`OPO_LIBRARY_BUILD`, or `../library/build`),
/// when there is one that these tests can use: the ceiling objects must exist and declare
/// that they hang under a host (proposal 0048). An older build is skipped with a message,
/// not failed, because the tests would then fail for a reason that is not in this code.
fn library_build() -> Option<PathBuf> {
    let dir = std::env::var_os("OPO_LIBRARY_BUILD")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../library/build")
        });
    let objects = dir.join("library/objects");
    let hung_under_host = |id: &str| {
        std::fs::read_to_string(objects.join(id).join("object.ifcx"))
            .is_ok_and(|text| text.contains("underside"))
    };
    let ready = objects
        .join("covering-suspended-ceiling/object.ifcx")
        .exists()
        && ["light-fixture", "air-terminal", "fire-sprinkler-head"]
            .into_iter()
            .all(hung_under_host);
    // `OPO_REQUIRE_CEILING_LIBRARY` is set where a library build is always there (the CI job
    // that builds the library): a missing or old build is a failure, never a skip.
    assert!(
        ready || std::env::var_os("OPO_REQUIRE_CEILING_LIBRARY").is_none(),
        "OPO_REQUIRE_CEILING_LIBRARY is set but {} has no library build with ceiling objects",
        dir.display()
    );
    if !ready {
        eprintln!(
            "skipped: no library build with ceiling objects at {} (set OPO_LIBRARY_BUILD)",
            dir.display()
        );
    }
    ready.then_some(dir)
}

/// Draw `spec` with `args` and return the SVG.
fn draw(name: &str, spec: &Value, args: &[&str]) -> String {
    let file = std::env::temp_dir().join(format!("opo-ceiling-{name}-{}.json", std::process::id()));
    std::fs::write(&file, spec.to_string()).unwrap();
    let out = opo().arg("scene").arg(&file).args(args).output().unwrap();
    std::fs::remove_file(&file).ok();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// The numbers of an attribute such as `points="x,y x,y"`: pairs of numbers.
fn pairs(text: &str, attr: &str) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    let key = format!("{attr}=\"");
    let mut rest = text;
    while let Some(i) = rest.find(&key) {
        rest = &rest[i + key.len()..];
        let end = rest.find('"').unwrap();
        for pt in rest[..end].split_whitespace() {
            if let Some((x, y)) = pt.split_once(',') {
                out.push([x.parse().unwrap(), y.parse().unwrap()]);
            }
        }
    }
    out
}

/// The points of every line in the groups of class `name` (`object-0`…), as drawn: y is down.
fn group_points(svg: &str, name: &str) -> Vec<[f64; 2]> {
    let open = format!("<g class=\"{name}\">");
    let mut out = Vec::new();
    let mut rest = svg;
    while let Some(i) = rest.find(&open) {
        rest = &rest[i + open.len()..];
        let end = rest.find("</g>").unwrap();
        out.extend(pairs(&rest[..end], "points"));
    }
    out
}

/// The middle of the box round `points`, in world coordinates (the SVG's y is down).
fn middle(points: &[[f64; 2]]) -> [f64; 2] {
    assert!(!points.is_empty(), "nothing is drawn");
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in points {
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    [(lo[0] + hi[0]) / 2.0, -(lo[1] + hi[1]) / 2.0]
}

fn close(got: [f64; 2], want: [f64; 2], what: &str) {
    assert!(
        (got[0] - want[0]).abs() < 2e-3 && (got[1] - want[1]).abs() < 2e-3,
        "{what}: at {got:?}, wanted {want:?}"
    );
}

fn view_box(svg: &str) -> String {
    let i = svg.find("viewBox=\"").unwrap() + 9;
    svg[i..i + svg[i..].find('"').unwrap()].to_owned()
}

/// The filled and hatched areas of the sheet, which are the walls: the lines of a `<path`.
fn areas(svg: &str) -> Vec<&str> {
    svg.lines().filter(|l| l.starts_with("<path")).collect()
}

/// A room 6 × 4 m that is not symmetrical (a stub of wall hangs from the north wall at 4.2 m),
/// with the ceiling of the object `ceiling` under it and the objects given.
fn room(root: &Path, wall: &str, ceiling: Value, objects: Vec<Value>) -> Value {
    json!({
        "root": root,
        "context": {"level_height": 3.0},
        "walls": [
            {"folder": wall, "inputs": {"path": [[0, 0], [6, 0], [6, 4], [0, 4], [0, 0]]}},
            {"folder": wall, "inputs": {"path": [[4.2, 4], [4.2, 2.4]]}}
        ],
        "elements": [ceiling],
        "objects": objects
    })
}

#[test]
fn the_ceiling_plan_lies_over_the_floor_plan_with_the_fixtures() {
    // A slab for the ceiling (its underside at 2.74 m) and the terminal fixture of proposal
    // 0048, which has no plan of its own: it is drawn by its outline seen from below.
    let Some(root) = fixtures_ready() else {
        return;
    };
    let objects = vec![
        json!({"folder": "examples/hosted/ceiling-terminal", "element": 0, "at": [1.5, 1.2],
               "angle": 30, "values": {"through": true}}),
        json!({"folder": "examples/hosted/ceiling-terminal", "element": 0, "at": [4.8, 2.7],
               "values": {"shape": "round", "size": 0.3, "recess": 0.1}}),
    ];
    let spec = room(
        &root,
        "library/templates/IfcWall",
        json!({
            "folder": "library/templates/IfcSlab",
            "values": {
                "layers": [
                    {"material": "plaster", "thickness": 0.06, "function": "finish"},
                    {"material": "concrete", "thickness": 0.2, "function": "structure", "core": true}
                ],
                "elevation_offset": 3.0
            },
            "inputs": {"boundary": [[0.2, 0.2], [5.8, 0.2], [5.8, 3.8], [0.2, 3.8]]}
        }),
        objects,
    );
    let ceiling = draw("fixture-c", &spec, &["--view", "ceiling"]);
    let floor = draw("fixture-p", &spec, &["--view", "plan"]);
    // One frame: same scale and same origin.
    assert_eq!(view_box(&ceiling), view_box(&floor));
    // The walls are the same drawing (nothing is mirrored or moved).
    assert_eq!(areas(&ceiling), areas(&floor));
    assert!(!areas(&ceiling).is_empty());
    // Each object is where the spec put it, on both sheets (y is down in the SVG).
    for (k, want) in [[1.5, 1.2], [4.8, 2.7]].into_iter().enumerate() {
        let name = format!("object-{k}");
        close(middle(&group_points(&ceiling, &name)), want, &name);
        close(middle(&group_points(&floor, &name)), want, &name);
        // The hole it cuts shows on the ceiling sheet, round it, and not on the floor plan.
        close(
            middle(&group_points(&ceiling, &format!("hole-{k}"))),
            want,
            "hole",
        );
        assert!(group_points(&floor, &format!("hole-{k}")).is_empty());
    }
    // The turned square is turned: its box is wider than the 0.4 m of its side.
    let pts = group_points(&ceiling, "object-0");
    let width = pts.iter().map(|p| p[0]).fold(f64::MIN, f64::max)
        - pts.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
    assert!(width > 0.45, "{width}");
    // The floor plan shows what is in the ceiling dashed; the ceiling sheet draws it solid.
    assert!(floor.contains("stroke-dasharray"));
}

#[test]
fn the_ceiling_is_cut_just_below_its_underside_and_can_be_cut_elsewhere() {
    let Some(root) = fixtures_ready() else {
        return;
    };
    let spec = room(
        &root,
        "library/templates/IfcWall",
        json!({
            "folder": "library/templates/IfcSlab",
            "values": {"layers": [{"material": "concrete", "thickness": 0.2, "function": "structure", "core": true}],
                       "elevation_offset": 3.0},
            "inputs": {"boundary": [[0.2, 0.2], [5.8, 0.2], [5.8, 3.8], [0.2, 3.8]]}
        }),
        vec![],
    );
    let a = draw("cut-a", &spec, &["--view", "ceiling"]);
    let b = draw(
        "cut-b",
        &spec,
        &["--view", "ceiling", "--cut-height", "2.5"],
    );
    assert_eq!(areas(&a), areas(&b), "the walls are solid at either height");
    // A ceiling is needed to know where to cut.
    let mut none = spec.clone();
    none["elements"] = json!([]);
    let file = std::env::temp_dir().join(format!("opo-ceiling-none-{}.json", std::process::id()));
    std::fs::write(&file, none.to_string()).unwrap();
    let out = opo()
        .args(["scene"])
        .arg(&file)
        .args(["--view", "ceiling"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).ok();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--cut-height"));
}

#[test]
fn a_tile_grid_ceiling_with_a_light_a_diffuser_and_a_sprinkler_lies_over_the_floor_plan() {
    let Some(build) = library_build() else {
        eprintln!("skipped: no built library (set OPO_LIBRARY_BUILD)");
        return;
    };
    let objects = vec![
        // A rectangular light turned 30°, a round downlight, a square diffuser turned 30°,
        // a slot diffuser and a sprinkler, all off the middle of the room.
        json!({"folder": "library/objects/light-fixture", "element": 0, "at": [1.5, 1.2], "angle": 30,
               "values": {"shape": "rectangular", "length": 0.6, "width": 0.3, "kind": "surface"}}),
        json!({"folder": "library/objects/light-fixture", "element": 0, "at": [3.0, 2.7]}),
        json!({"folder": "library/objects/air-terminal", "element": 0, "at": [4.8, 1.5], "angle": 30}),
        json!({"folder": "library/objects/air-terminal", "element": 0, "at": [2.4, 3.3],
               "values": {"kind": "linear_slot"}}),
        // The sprinkler is in the middle of a tile (the grid lines are at x = 0.3 + 0.6 k and
        // y = 0.5 + 0.6 k).
        json!({"folder": "library/objects/fire-sprinkler-head", "element": 0, "at": [5.4, 3.2]}),
    ];
    // The ceiling fills the room: its boundary is the inner faces of the walls (the block wall
    // is 0.216 m thick, on its path).
    let mut spec = room(
        &build,
        "library/objects/wall-block",
        json!({
            "folder": "library/objects/covering-suspended-ceiling",
            "values": {"height": 2.7},
            "inputs": {"boundary": [[0.108, 0.108], [5.892, 0.108], [5.892, 3.892], [0.108, 3.892]]}
        }),
        objects,
    );
    // A door in the south wall: its head shows on the ceiling sheet as a line across it.
    spec["objects"]
        .as_array_mut()
        .unwrap()
        .push(json!({"folder": "library/objects/door-single-swing", "wall": 0, "at": 1.2}));
    let ceiling = draw("lib-c", &spec, &["--view", "ceiling"]);
    let floor = draw("lib-p", &spec, &["--view", "plan"]);
    assert_eq!(view_box(&ceiling), view_box(&floor));
    // The door opens the wall at 1.2 m but not at the ceiling: above its head the wall is
    // whole, as the floor plan of the room without the door draws it.
    assert_ne!(areas(&ceiling), areas(&floor));
    let mut no_door = spec.clone();
    no_door["objects"].as_array_mut().unwrap().pop();
    let walls_only = draw("lib-w", &no_door, &["--view", "plan"]);
    assert_eq!(areas(&ceiling), areas(&walls_only));
    let wanted = [[1.5, 1.2], [3.0, 2.7], [4.8, 1.5], [2.4, 3.3], [5.4, 3.2]];
    for (k, want) in wanted.into_iter().enumerate() {
        let name = format!("object-{k}");
        let (c, f) = (group_points(&ceiling, &name), group_points(&floor, &name));
        close(middle(&c), want, &format!("{name} on the ceiling plan"));
        close(middle(&f), want, &format!("{name} on the floor plan"));
    }
    // The terminals that cut a hole show it; the grid is drawn from its own lines.
    for k in [0usize, 1] {
        assert!(
            !group_points(&ceiling, &format!("hole-{k}")).is_empty(),
            "hole-{k}"
        );
    }
    assert!(group_points(&ceiling, "ceiling-0").len() > 100);
    assert!(group_points(&floor, "ceiling-0").is_empty());
    // The sides of the door's opening show on the ceiling sheet: two dashed lines across the
    // wall (the door is in the south wall, so they are vertical), as far apart as the opening
    // is wide, each as long as the wall is thick.
    let head = group_points(&ceiling, "head-0");
    assert_eq!(head.len(), 4, "{head:?}");
    assert!((head[0][0] - head[1][0]).abs() < 1e-6 && (head[2][0] - head[3][0]).abs() < 1e-6);
    assert!((head[0][1] - head[1][1]).abs() > 0.2, "across the wall");
    assert!(
        (head[0][0] - head[2][0]).abs() > 0.7,
        "the width of the door"
    );
    assert!(ceiling.contains("<g class=\"head-0\">"));
    assert!(group_points(&floor, "head-0").is_empty());
    // The ceiling fills the room, wall face to wall face.
    let trim = group_points(&ceiling, "ceiling-0");
    let (lo, hi) = (
        [0, 1].map(|i| trim.iter().map(|p| p[i]).fold(f64::MAX, f64::min)),
        [0, 1].map(|i| trim.iter().map(|p| p[i]).fold(f64::MIN, f64::max)),
    );
    close([lo[0], -hi[1]], [0.108, 0.108], "the ceiling's near corner");
    close([hi[0], -lo[1]], [5.892, 3.892], "the ceiling's far corner");
    // The walls are drawn over the grid: it runs under the cut stub, not over its hatch.
    let first_grid = ceiling.find("<g class=\"ceiling-0\">").unwrap();
    let body = ceiling.find("</defs>").unwrap_or(0);
    assert!(first_grid < body + ceiling[body..].find("<path").unwrap());
    // The floor plan shows the door: its swing and the parts the plane cuts; the ceiling
    // sheet shows no swing.
    assert!(
        !group_points(&floor, "wall-object-0").is_empty(),
        "the swing"
    );
    assert!(group_points(&ceiling, "wall-object-0").is_empty());
    assert!(
        floor.matches("<path").count() > walls_only.matches("<path").count(),
        "the leaf and frame are cut"
    );
}

#[test]
fn a_beam_above_the_ceiling_shows_dashed_only_when_asked() {
    let spec = json!({
        "root": fixtures(),
        "elements": [
            {"folder": "library/templates/IfcSlab",
             "values": {"layers": [{"material": "concrete", "thickness": 0.2, "function": "structure", "core": true}],
                        "elevation_offset": 3.0},
             "inputs": {"boundary": [[0, 0], [6, 0], [6, 4], [0, 4]]}},
            {"folder": "library/templates/IfcBeam", "inputs": {"path": [[0, 2, 2.9], [6, 2, 2.9]]}}
        ]
    });
    let without = draw("beam-off", &spec, &["--view", "ceiling"]);
    let with = draw("beam-on", &spec, &["--view", "ceiling", "--beams"]);
    assert!(group_points(&without, "beam-1").is_empty());
    let beam = group_points(&with, "beam-1");
    // Along the beam's path (y = 2), whatever its width, and dashed.
    close(middle(&beam), [3.0, 2.0], "the beam");
    assert!(with.contains("stroke-dasharray"));
}

#[test]
fn an_object_with_a_reflected_plan_draws_it_in_the_ceiling_view() {
    // The sprinkler head of the library has `rcp.*` symbols (a circle with a cross): the
    // ceiling sheet draws them, circle included, and the floor plan keeps its own symbols.
    let Some(build) = library_build() else {
        return;
    };
    let sprinkler = build.join("library/objects/fire-sprinkler-head");
    let Ok(text) = std::fs::read_to_string(sprinkler.join("object.ifcx")) else {
        return;
    };
    if !text.contains("rcp.medium") {
        return;
    }
    let spec = room(
        &build,
        "library/objects/wall-block",
        json!({
            "folder": "library/objects/covering-suspended-ceiling",
            "values": {"height": 2.7},
            "inputs": {"boundary": [[0.108, 0.108], [5.892, 0.108], [5.892, 3.892], [0.108, 3.892]]}
        }),
        vec![
            json!({"folder": "library/objects/fire-sprinkler-head", "element": 0, "at": [2.1, 1.7]}),
        ],
    );
    let ceiling = draw("rcp-sprinkler", &spec, &["--view", "ceiling"]);
    let pts = group_points(&ceiling, "object-0");
    // A circle is drawn as many short chords: more points than a cross and a box have.
    assert!(pts.len() > 16, "no circle drawn: {} points", pts.len());
    close(middle(&pts), [2.1, 1.7], "sprinkler");
}
