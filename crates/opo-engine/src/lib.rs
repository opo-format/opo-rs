//! The OPO engine for applications (Curva, a Rhino plug-in): one small, stable entry point to
//! the reference implementation.
//!
//! An application loads an [`Object`], shows its [`Parameter`]s and [`SlotInfo`]s, evaluates it
//! with the user's values ([`Object::evaluate`]), and gets back exact geometry only (decision
//! 0029): solids as [`Body`] trees of NURBS-bounded extrusions, drawing symbols as NURBS curves.
//! It builds the shapes with its own geometry engine. Walls are joined and openings cut by
//! [`build_scene`] (decisions 0026 and 0028, proposals 0004 and 0006), so every application
//! gets the same corners.
//!
//! Coordinates are metres; an object's own coordinates have x along its host's path, y towards
//! the host's front (left of the path) and z up.

use std::path::Path;

use opo_model::{Lod, PartCategory, TypeDefinition};
pub use opo_recipe::cuts;
mod elements;
pub use elements::{CutPart, SceneElement, merge_by_material};
use opo_recipe::exact::Exact;
pub use opo_recipe::exact::{Body, LoftFace, Loop, NurbsCurve, Profile, area_vector, loft_faces};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

/// An engine error, in words for the user.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn err(e: impl std::fmt::Display) -> Error {
    Error(e.to_string())
}

/// Where nested objects are found: object ids `opo-format.org/<path>` resolve to
/// `<root>/<path>`.
pub struct Library {
    resolver: opo_recipe::load::DirResolver,
}

impl Library {
    /// A library rooted at a folder.
    pub fn new(root: &Path) -> Library {
        Library {
            resolver: opo_recipe::load::DirResolver {
                prefix: "opo-format.org/".into(),
                root: root.to_path_buf(),
            },
        }
    }

    /// Load the object in a folder (an unpacked `.opo`: `object.ifcx` and `layers/`).
    pub fn load(&self, folder: &Path) -> Result<Object, Error> {
        Ok(Object {
            def: opo_recipe::load::load_type(folder).map_err(err)?,
        })
    }

    /// Load an object held in memory: the bytes of a `.opo` package (a zip holding
    /// `object.ifcx`) or of an `object.ifcx` alone. `name` says where the bytes came from, in
    /// errors. Objects it nests still resolve from the library's folder.
    pub fn load_bytes(&self, name: &str, bytes: &[u8]) -> Result<Object, Error> {
        let text = if bytes.starts_with(b"PK\x03\x04") {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
                .map_err(|e| Error(format!("{name}: {e}")))?;
            let mut entry = zip
                .by_name("object.ifcx")
                .map_err(|_| Error(format!("{name}: no object.ifcx")))?;
            let mut text = String::new();
            std::io::Read::read_to_string(&mut entry, &mut text)
                .map_err(|e| Error(format!("{name}: {e}")))?;
            text
        } else {
            String::from_utf8(bytes.to_vec()).map_err(|e| Error(format!("{name}: {e}")))?
        };
        Ok(Object {
            def: opo_recipe::load::load_type_json(&text, name).map_err(err)?,
        })
    }
}

/// Where an object is evaluated: its storey and the plan view (spec §4.7; the `level` and
/// `view` names an object's formulas read). An object's z = 0 is its storey's elevation, so
/// the application lifts what the engine returns by `level_elevation`; heights here are
/// measured from the storey.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Context {
    /// Elevation of the storey (`level.elevation`), in metres.
    pub level_elevation: f64,
    /// Height of the storey, floor to floor (`level.height`): a wall whose top follows the
    /// storey reaches it.
    pub level_height: f64,
    /// Height of the plan cut above the storey (`view.cut_height`).
    pub cut_height: f64,
}

impl Default for Context {
    /// A 3 m storey at elevation 0, cut at 1.2 m (the conformance suite's default context).
    fn default() -> Context {
        Context {
            level_elevation: 0.0,
            level_height: 3.0,
            cut_height: 1.2,
        }
    }
}

/// An object type: its parameters, slots and recipe.
#[derive(Debug, Clone)]
pub struct Object {
    def: TypeDefinition,
}

/// A parameter, for the application's settings panel.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Parameter {
    /// Name used in values.
    pub name: String,
    /// Label for the user.
    pub label: String,
    /// Group in the panel.
    pub group: String,
    /// Kind: `length`, `angle`, `number`, `integer`, `boolean`, `choice`, `text`, `material`,
    /// `colour`, `layers`, `property_set` or `component`.
    pub kind: String,
    /// Default value.
    pub default: Json,
    /// Choices of a `choice` parameter.
    pub options: Vec<String>,
}

/// A slot: geometry the user draws (a wall's path).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SlotInfo {
    /// Name used in inputs.
    pub name: String,
    /// Kind: `polyline`, `points`, …
    pub kind: String,
    /// Default geometry.
    pub default: Option<Json>,
}

fn kind_name<T: Serialize>(k: &T) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

impl Object {
    /// The object's type definition.
    pub fn definition(&self) -> &TypeDefinition {
        &self.def
    }

    /// Its parameters, in order.
    pub fn parameters(&self) -> Vec<Parameter> {
        self.def
            .parameters
            .iter()
            .map(|p| Parameter {
                name: p.name.clone(),
                label: p.label.clone(),
                group: p.group.clone(),
                kind: kind_name(&p.kind),
                default: p.default.clone(),
                options: match &p.options {
                    Some(opo_model::Options::List(l)) => l.clone(),
                    _ => Vec::new(),
                },
            })
            .collect()
    }

    /// Its slots.
    pub fn slots(&self) -> Vec<SlotInfo> {
        self.def
            .slots
            .iter()
            .flatten()
            .map(|s| SlotInfo {
                name: s.name.clone(),
                kind: kind_name(&s.kind),
                default: s.default.clone(),
            })
            .collect()
    }

    /// Evaluate with the user's parameter `values` and slot `inputs` (missing ones take their
    /// defaults), and, for a hosted object, the values its host provides
    /// ([`Evaluated::provides`] of the host). A hosted object's flips are values too:
    /// `{"flip": {"x": "right", "y": "back"}}` hinges a door on the right and swings it to the
    /// back; the engine mirrors its geometry for every axis not at its first declared value
    /// (see [`Evaluated::flips`]). Evaluated in the default [`Context`] (a 3 m storey, cut at
    /// 1.2 m).
    pub fn evaluate(
        &self,
        library: &Library,
        values: &Map<String, Json>,
        inputs: &Map<String, Json>,
        host: Option<&Map<String, Json>>,
    ) -> Result<Evaluated<'_>, Error> {
        self.evaluate_in(library, values, inputs, host, &Context::default())
    }

    /// [`Object::evaluate`] on a given storey and plan cut: a wall whose top follows the
    /// storey is as high as `context.level_height`, and plans are cut at
    /// `context.cut_height`. Evaluate every wall of a storey, and the objects placed in them,
    /// with the same context.
    pub fn evaluate_in(
        &self,
        library: &Library,
        values: &Map<String, Json>,
        inputs: &Map<String, Json>,
        host: Option<&Map<String, Json>>,
        context: &Context,
    ) -> Result<Evaluated<'_>, Error> {
        let mut ctx = host
            .map(|h| opo_recipe::host::hosted_context_for(&self.def, values, h))
            .unwrap_or_default();
        ctx.insert(
            "level".into(),
            serde_json::json!({
                "elevation": context.level_elevation,
                "height": context.level_height,
            }),
        );
        ctx.insert(
            "view".into(),
            serde_json::json!({ "cut_height": context.cut_height }),
        );
        let input = opo_recipe::Input {
            values: values.clone(),
            inputs: inputs.clone(),
            context: ctx,
        };
        let ev = opo_recipe::run(&self.def, &input, &library.resolver).map_err(err)?;
        Ok(Evaluated { object: self, ev })
    }
}

/// One solid of an object's model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Part {
    /// The exact solid.
    pub body: Body,
    /// Material key in the object's materials.
    pub material: Option<String>,
    /// Part name (`Frame`, `Leaf`…).
    pub part: Option<String>,
    /// Part category, for levels of detail (proposal 0005).
    pub category: Option<PartCategory>,
}

/// Where a hosted object stands and how it flips (opo#50): its insertion point, directions and
/// the planes it is mirrored across, all in one coordinate system (the object's own, or the
/// world's after [`Frame::placed`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Frame {
    /// The insertion point: the type's `insertion.point`, `[0, 0, 0]` if it has none.
    pub origin: [f64; 3],
    /// Along the host (the object's x).
    pub along: [f64; 3],
    /// Across the host, towards its front (the object's y).
    pub across: [f64; 3],
    /// Up (the object's z).
    pub up: [f64; 3],
    /// How far across its host the object's y = 0 lies from the host's location line, with
    /// its flips taken into account ([`Evaluated::seat`]).
    pub seat: f64,
    /// Whether the object is flipped on `x` (hinge side) and on `y` (swing side).
    pub flips: [bool; 2],
    /// The plane the `x` flip mirrors across: a point on it and its normal (the object's
    /// x = 0, so the normal is `along`).
    pub mirror_x: ([f64; 3], [f64; 3]),
    /// The plane the `y` flip mirrors across: the object's y = 0, so the normal is `across`.
    pub mirror_y: ([f64; 3], [f64; 3]),
}

impl Frame {
    /// The frame in world coordinates for an object placed by [`Placement`]-style numbers: a
    /// point `o` and unit direction `d` of the wall's path where the object stands, and the
    /// `lift` of its z = 0 above the storey. This is the map [`build_scene`] uses, so the
    /// frame agrees with the geometry it returns.
    pub fn placed(&self, o: [f64; 2], d: [f64; 2], lift: f64) -> Frame {
        let place = |q: [f64; 3]| {
            let y = q[1] + self.seat;
            [
                o[0] + q[0] * d[0] - y * d[1],
                o[1] + q[0] * d[1] + y * d[0],
                q[2] + lift,
            ]
        };
        let dir = |v: [f64; 3]| [v[0] * d[0] - v[1] * d[1], v[0] * d[1] + v[1] * d[0], v[2]];
        let plane = |(p, n): ([f64; 3], [f64; 3])| (place(p), dir(n));
        Frame {
            origin: place(self.origin),
            along: dir(self.along),
            across: dir(self.across),
            up: self.up,
            seat: self.seat,
            flips: self.flips,
            mirror_x: plane(self.mirror_x),
            mirror_y: plane(self.mirror_y),
        }
    }
}

/// One drawing item of a plan: curves to draw or an area to hatch, in plan coordinates.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DrawingItem {
    /// Curves (z = 0).
    pub curves: Vec<NurbsCurve>,
    /// An area (for hatched regions).
    pub area: Option<Profile>,
    /// Line class (`cut`, `projected`, `hidden`, `symbol`…).
    pub class: Option<String>,
    /// Role (`swing`, `opening`, `layer`…).
    pub role: Option<String>,
    /// For an area: the key, in the object's materials, of the material whose cut hatch fills
    /// it (a door's open leaf is hatched with the leaf's material), or `None` for no hatch.
    pub material: Option<String>,
    /// Part category of the item (proposal 0005): the overlay items of a category stand for
    /// the parts of that category that [`Evaluated::plan_cut`] leaves out.
    pub category: Option<PartCategory>,
}

/// An evaluated object.
#[derive(Debug, Clone)]
pub struct Evaluated<'a> {
    object: &'a Object,
    ev: opo_recipe::Evaluation,
}

fn lod_suffix(lod: Lod) -> &'static str {
    match lod {
        Lod::Low => "low",
        Lod::Medium => "medium",
        _ => "high",
    }
}

fn material_key(
    item: &opo_model::RepresentationItem,
    ev: &opo_recipe::Evaluation,
    g: &opo_recipe::Geometry,
) -> Result<Option<String>, Error> {
    Ok(
        match opo_recipe::resolve_material(item, &ev.env, g).map_err(err)? {
            Some(opo_feel::Value::String(k)) if !k.is_empty() => Some(k),
            _ => None,
        },
    )
}

/// An empty union: a solid already covered by a sibling (see `opo_recipe::exact`).
fn is_nothing(b: &Body) -> bool {
    matches!(b, Body::Union { of } if of.is_empty())
}

impl Evaluated<'_> {
    /// The object.
    pub fn object(&self) -> &Object {
        self.object
    }

    /// Whether the object is mirrored across x = 0 (flip `x`, a door's hinge side) and across
    /// y = 0 (flip `y`, its swing side): an axis given a value other than its first declared
    /// one. Everything the engine returns for the object is already mirrored.
    pub fn flips(&self) -> [bool; 2] {
        opo_recipe::host::flips(&self.object.def, &self.ev)
    }

    /// A body mirrored for the object's flips.
    fn mirrored(&self, b: &Body) -> Body {
        match self.flips() {
            [false, false] => b.clone(),
            m => b.mapped(&|p| opo_recipe::host::mirror_point(p, m)),
        }
    }

    /// How far across its host this object's y = 0 lies from the host's location line
    /// (towards the front), for a host providing `host` (its [`Evaluated::provides`]): the
    /// object's seat (proposal 0004). An object flipped on `y` seats on the host's back the
    /// way it would on its front. [`build_scene`] places objects with it.
    pub fn seat(&self, host: &Map<String, Json>) -> f64 {
        opo_recipe::host::flipped_seat_y(&self.object.def, &self.ev, host)
    }

    /// The object's frame for a host providing `host`: its insertion point, directions, seat
    /// and the planes its flips mirror across, in its own coordinates (opo#50). An application
    /// that places the object itself reads this instead of working the middle of the object
    /// out from its geometry; [`Frame::placed`] gives it in the world.
    pub fn frame(&self, host: &Map<String, Json>) -> Frame {
        let point = self
            .object
            .def
            .host
            .as_ref()
            .and_then(|h| h.extra.get("insertion"))
            .and_then(|i| i.get("point"))
            .and_then(|p| match p {
                Json::String(e) => self.ev.eval(e).ok().map(|v| v.to_json()),
                other => Some(other.clone()),
            })
            .and_then(|p| {
                let a = p.as_array()?;
                let n = |i: usize| a.get(i).and_then(Json::as_f64);
                Some([n(0)?, n(1)?, n(2).unwrap_or(0.0)])
            })
            .unwrap_or([0.0; 3]);
        Frame {
            origin: point,
            along: [1.0, 0.0, 0.0],
            across: [0.0, 1.0, 0.0],
            up: [0.0, 0.0, 1.0],
            seat: self.seat(host),
            flips: self.flips(),
            mirror_x: ([0.0; 3], [1.0, 0.0, 0.0]),
            mirror_y: ([0.0; 3], [0.0, 1.0, 0.0]),
        }
    }

    /// Evaluate a FEEL expression in the object's environment (a derived value, a parameter).
    pub fn value(&self, expr: &str) -> Result<Json, Error> {
        Ok(self.ev.eval(expr).map_err(err)?.to_json())
    }

    /// The 3D model at a level of detail (`model.low`, `model.medium` or `model.high`), as
    /// exact solids. 3D views show high detail by default (proposal 0005). An item whose
    /// operation has no exact form yet is an error naming its recipe step, so no mesh ever
    /// stands in.
    pub fn model(&self, lod: Lod) -> Result<Vec<Part>, Error> {
        let id = format!("model.{}", lod_suffix(lod));
        let rep = self
            .object
            .def
            .representation(&id)
            .ok_or_else(|| Error(format!("the object has no {id}")))?;
        self.parts(&id, rep.items.iter().flatten())
    }

    /// The exact solids of representation items (voids left out), as parts. `id` names the
    /// representation in errors.
    fn parts<'r>(
        &self,
        id: &str,
        items: impl IntoIterator<Item = &'r opo_model::RepresentationItem>,
    ) -> Result<Vec<Part>, Error> {
        let mut out = Vec::new();
        for item in items {
            if item.role.as_deref() == Some("void") {
                continue;
            }
            for g in self.ev.items(&item.geometry).map_err(err)? {
                if g.solid().is_none() {
                    continue;
                }
                let body = match &g.exact {
                    Some(Exact::Body { body }) => body.clone(),
                    _ => {
                        return Err(Error(format!(
                            "{id}: step {} has no exact geometry yet",
                            item.geometry
                        )));
                    }
                };
                if is_nothing(&body) {
                    continue;
                }
                out.push(Part {
                    body: self.mirrored(&body),
                    material: material_key(item, &self.ev, &g)?,
                    part: item.part.clone(),
                    category: item.category,
                });
            }
        }
        Ok(out)
    }

    /// The solids a plan at a level of detail is cut from: the parts of the model the plan is
    /// derived from that the level-of-detail table shows in plans (proposal 0005). Parts it
    /// hides (a lintel) or draws as a symbol (a door's leaf, drawn open by
    /// [`Evaluated::plan_symbols`]) are left out, and so are voids. The application cuts these
    /// at the view's cut height and draws [`Evaluated::plan_symbols`] over them; together they
    /// are OPO's plan. Empty when the plan is drawn, not derived from the 3D.
    pub fn plan_cut(&self, lod: Lod) -> Result<Vec<Part>, Error> {
        let id = format!("plan.{}", lod_suffix(lod));
        let Some(rep) = self.object.def.representation(&id) else {
            return Ok(Vec::new());
        };
        let Some(d) = &rep.derive else {
            return Ok(Vec::new());
        };
        let table = opo_model::LodTable::default();
        let items = opo_recipe::derive::source_items(
            &self.object.def,
            d,
            opo_model::DrawingView::of(rep.context),
            &table,
        )
        .map_err(err)?;
        self.parts(&d.from, items)
    }

    /// The opening this object cuts in its host, as one exact solid, or `None` if it cuts
    /// none.
    pub fn void(&self) -> Result<Option<Body>, Error> {
        let step = self
            .object
            .def
            .host
            .as_ref()
            .and_then(|h| h.void.as_ref())
            .and_then(|v| v.get("geometry"))
            .and_then(Json::as_str);
        let Some(step) = step else { return Ok(None) };
        let mut bodies = Vec::new();
        for g in self.ev.items(step).map_err(err)? {
            match g.exact {
                Some(Exact::Body { body }) if !is_nothing(&body) => bodies.push(body),
                Some(Exact::Body { .. }) => {}
                _ => return Err(Error(format!("void step {step} has no exact geometry yet"))),
            }
        }
        let mut bodies: Vec<Body> = bodies.iter().map(|b| self.mirrored(b)).collect();
        Ok(match bodies.len() {
            0 => None,
            1 => bodies.pop(),
            _ => Some(Body::Union { of: bodies }),
        })
    }

    /// The symbols and areas of the plan at a level of detail that are not cut from the 3D:
    /// the object's own 2D items, and the overlay items the level-of-detail table draws (a
    /// door's swing, opening lines, its open leaf as a hatched area). Where the plan is derived
    /// from the 3D, the application cuts [`Evaluated::plan_cut`] for the rest (its live plans).
    pub fn plan_symbols(&self, lod: Lod) -> Result<Vec<DrawingItem>, Error> {
        let id = format!("plan.{}", lod_suffix(lod));
        let Some(rep) = self.object.def.representation(&id) else {
            return Ok(Vec::new());
        };
        let table = opo_model::LodTable::default();
        let mut out = Vec::new();
        for item in opo_recipe::derive::drawn_items(rep, &table) {
            for mut g in self.ev.items(&item.geometry).map_err(err)? {
                let (curves, area) = match g.exact.take() {
                    Some(Exact::Curves { curves, .. }) => (curves, None),
                    Some(Exact::Profile { profile, .. }) => (Vec::new(), Some(profile)),
                    Some(Exact::Body { .. }) => continue,
                    None => {
                        if matches!(g.shape, opo_recipe::Shape::Text { .. }) {
                            continue;
                        }
                        return Err(Error(format!(
                            "{id}: step {} has no exact geometry yet",
                            item.geometry
                        )));
                    }
                };
                let material = match (&area, &item.hatch) {
                    (Some(_), Some(h)) => {
                        let probe = opo_model::RepresentationItem {
                            material: Some(h.clone()),
                            ..item.clone()
                        };
                        material_key(&probe, &self.ev, &g)?
                    }
                    _ => None,
                };
                let m = self.flips();
                let f = |p: [f64; 3]| opo_recipe::host::mirror_point(p, m);
                out.push(DrawingItem {
                    curves: curves.iter().map(|c| c.mapped(&f)).collect(),
                    area: area.map(|a| a.mapped(&f)),
                    class: item.class.as_ref().map(kind_name),
                    role: item.role.clone(),
                    material,
                    category: item.category,
                });
            }
        }
        Ok(out)
    }

    /// Where a picked point lies on this wall: the distance along its path of the nearest
    /// point (the `at` of a [`Placement`]), and how far the picked point is from the path in
    /// plan. Works for a click in a plan and for a point picked on a wall face in 3D (its
    /// height is ignored). A point further from the path than half the wall's thickness plus
    /// a little is not on the wall: the application decides how much to allow.
    pub fn locate(&self, point: [f64; 3]) -> Result<(f64, f64), Error> {
        let plan = opo_recipe::joins::WallPlan::from_evaluation(&self.ev).map_err(err)?;
        if let Some(curve) = &plan.curve {
            return Ok(opo_recipe::chord::locate(curve, [point[0], point[1]]));
        }
        Ok(opo_recipe::joins::locate(&plan.path, [point[0], point[1]]))
    }

    /// The chord of an opening `width` wide placed at distance `at` along this wall's path
    /// (proposal 0013 §4): two points on the path, at equal path lengths either side of `at`,
    /// whose straight distance is `width`. A hosted object's frame sits at the middle of the
    /// chord with x along it. In a straight wall the chord is the stretch of path itself.
    /// Refused where the ends would lie off the path or `width` is more than the arc allows.
    pub fn chord(&self, at: f64, width: f64) -> Result<opo_recipe::chord::Chord, Error> {
        let plan = opo_recipe::joins::WallPlan::from_evaluation(&self.ev).map_err(err)?;
        match &plan.curve {
            Some(curve) => opo_recipe::chord::chord(curve, at, width).map_err(err),
            None => {
                let (o, d) = opo_recipe::joins::point_at(&plan.path, at);
                let half = [d[0] * width / 2.0, d[1] * width / 2.0];
                Ok(opo_recipe::chord::Chord {
                    at,
                    width,
                    start: [o[0] - half[0], o[1] - half[1]],
                    end: [o[0] + half[0], o[1] + half[1]],
                    middle: o,
                    direction: d,
                    sagitta: 0.0,
                })
            }
        }
    }

    /// The values this wall provides to an object whose opening has the chord `chord` (from
    /// [`Evaluated::chord`]): every offset measured from the chord plane at the middle of the
    /// chord, not from the path (proposal 0013 §4). `thickness` is the wall's real thickness.
    pub fn provides_at(
        &self,
        chord: &opo_recipe::chord::Chord,
    ) -> Result<Map<String, Json>, Error> {
        Ok(opo_recipe::chord::on_chord_plane(&self.provides()?, chord))
    }

    /// The values a host (a wall) provides to the objects placed in it (proposal 0004).
    pub fn provides(&self) -> Result<Map<String, Json>, Error> {
        opo_recipe::host::provides(&self.object.def, &self.ev).map_err(err)
    }
}

/// A wall of a scene after joining, with the openings of its hosted objects cut out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SceneWall {
    /// The wall as one closed solid (decision 0028).
    pub body: Body,
    /// Its layers in plan where it is cut, for hatching, with material keys: one entry per
    /// layer of the wall type, front to back, as finished areas (the openings already cut
    /// out; an empty union where nothing of a layer is left).
    pub layers: Vec<(Profile, Option<String>)>,
    /// Its layers after the cuts between elements (proposal 0011), as solids with their
    /// volumes, in the order of `layers`. Empty when the scene has no other element and for a
    /// wall along an arc. The openings are taken as prisms at the plan's cut height.
    pub cut: Vec<CutPart>,
    /// What a vertical section across the wall needs (see [`SceneWall::section`]); `None` for
    /// a wall along an arc.
    pub section: Option<WallSection>,
    /// What the engine did that the user should know: a top line it could not use, an opening
    /// cut off by the top line (proposal 0019). Empty when there is nothing to say.
    pub notes: Vec<String>,
}

/// The layers of a wall and its voids, as a vertical section across the wall needs them
/// (proposal 0010).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WallSection {
    /// The layers front to back with the material key of each.
    pub layers: Vec<(opo_recipe::wrap::WrapLayer, Option<String>)>,
    /// Offset of the wall's front (left) face from its path.
    pub left: f64,
    /// The wall's thickness.
    pub thickness: f64,
    /// Height of the wall's bottom and top.
    pub heights: [f64; 2],
    /// Its voids: the range along the path, as a distance from its start, and the void.
    pub voids: Vec<([f64; 2], opo_recipe::wrap::SectionVoid)>,
    /// The top line (proposal 0019): points `[distance along the path, height above the
    /// wall's bottom]`. Empty: the top is flat at `heights[1]`. `heights[1]` is then the
    /// highest point.
    pub top_line: Vec<[f64; 2]>,
    /// The bottom line (proposal 0024): points `[distance along the path, height above the
    /// wall's bottom]`. Empty: the underside is flat at `heights[0]`.
    pub bottom_line: Vec<[f64; 2]>,
    /// The top face (proposal 0024): its height above the wall's bottom on the path at distance
    /// 0, and its slopes along and across the wall in degrees. A section is cut by the face
    /// where it is cut, sloped across the wall.
    pub face: Option<[f64; 3]>,
    /// The path of the wall, for a face on a bent path (the face is one plane in the frame of
    /// the first leg; a section across a later leg sees it turned).
    pub path: Vec<[f64; 2]>,
}

impl SceneWall {
    /// The layers in a vertical section across the wall at distance `at` along its path
    /// (proposal 0010), as areas with `x` the height and `y` the offset from the path
    /// (positive to the left). The openings that the section passes through are cut from
    /// every layer, and the layers that wrap turn under the head and over the sill, stopping
    /// on the frame of a hosted object that has one. A wall along an arc gives nothing.
    pub fn section(&self, at: f64) -> Vec<(Profile, Option<String>)> {
        let Some(s) = &self.section else {
            return Vec::new();
        };
        let voids: Vec<_> = s
            .voids
            .iter()
            .filter(|(a, _)| a[0] < at && at < a[1])
            .map(|(_, v)| v.clone())
            .collect();
        let layers: Vec<_> = s.layers.iter().map(|(l, _)| *l).collect();
        // Under a top line the section is as high as the line is where it is cut (a step:
        // the higher side).
        let top = if s.top_line.len() >= 2 {
            let line = opo_recipe::top_line::TopLine {
                points: s.top_line.clone(),
            };
            s.heights[0] + line.at_right(at).max(line.at_left(at))
        } else {
            s.heights[1]
        };
        let bottom = if s.bottom_line.len() >= 2 {
            let line = opo_recipe::top_line::TopLine {
                points: s.bottom_line.clone(),
            };
            s.heights[0] + line.at_right(at).min(line.at_left(at))
        } else {
            s.heights[0]
        };
        let mut areas = opo_recipe::wrap::section_areas_at(
            &layers,
            s.left,
            s.thickness,
            bottom,
            top,
            &voids,
            Some(at),
        );
        // Under a top face the section is cut by the plane where it is cut, sloped across the
        // wall (proposal 0024): the area above the line `x = c + k * y` goes (`x` the height, `y`
        // the offset from the path).
        if let Some([h, along, across]) = s.face {
            // The plane in the frame of the first leg: gradient (kx, ky) along and across it.
            let (kx, ky) = (along.to_radians().tan(), across.to_radians().tan());
            let u0 = opo_recipe::joins::point_at(&s.path, 0.0).1;
            let (pt, d) = opo_recipe::joins::point_at(&s.path, at);
            let p0 = s.path[0];
            let (dx, dy) = (pt[0] - p0[0], pt[1] - p0[1]);
            let (ps, pn) = (dx * u0[0] + dy * u0[1], -dx * u0[1] + dy * u0[0]);
            // The section's own directions in that frame.
            let (ds, dn) = (d[0] * u0[0] + d[1] * u0[1], -d[0] * u0[1] + d[1] * u0[0]);
            let c = s.heights[0] + h + ps * kx + pn * ky;
            let k = kx * (-dn) + ky * ds;
            let (y0, y1) = (s.left - s.thickness - 1.0, s.left + 1.0);
            let ring = [
                (c + k * y0, y0),
                (c + k * y1, y1),
                (c + k * y1 + 1000.0, y1),
                (c + k * y0 + 1000.0, y0),
                (c + k * y0, y0),
            ];
            let above = opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
                opo_recipe::LineString::from(ring.to_vec()),
                vec![],
            )]);
            for a in &mut areas {
                if !a.0.is_empty() {
                    *a = opo_recipe::joins::difference_exact(a, &above);
                }
            }
        }
        areas
            .into_iter()
            .zip(&s.layers)
            .map(|(a, (_, m))| {
                let profile = if a.0.is_empty() {
                    Profile::Union { of: Vec::new() }
                } else {
                    Profile::polygons(&a)
                };
                (profile, m.clone())
            })
            .collect()
    }
}

/// A hosted object of a scene, placed in the world.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SceneObject {
    /// Its solids.
    pub parts: Vec<Part>,
    /// Its plan symbols.
    pub symbols: Vec<DrawingItem>,
    /// The solids its plan is cut from ([`Evaluated::plan_cut`]).
    pub plan_cut: Vec<Part>,
    /// The opening it cuts in its wall, placed (already cut from the wall's body).
    pub void: Option<Body>,
}

/// A scene built: walls and the objects in them, in world coordinates.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Scene {
    /// The walls, in the order given.
    pub walls: Vec<SceneWall>,
    /// The hosted objects, in the order given.
    pub objects: Vec<SceneObject>,
    /// The other elements (slabs, columns…) in the order given, with their layers cut
    /// (proposal 0011).
    pub elements: Vec<SceneElement>,
}

/// Where the distance `at` of a [`Placement`] is measured from (proposal 0026).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    /// The start of the path, along the path (the distance of proposal 0013).
    #[default]
    Start,
    /// The end of the path, back along the path: the object lies `at` before the end.
    End,
    /// A drawn vertex of the path (the start of the path is vertex 0), along the path: `at` is
    /// signed, positive in the direction of travel. The distance is measured on the drawn
    /// lines, from the point where they meet, so the object keeps its place when the corner
    /// radius changes.
    Vertex(usize),
}

/// An object placed in a wall of a scene.
#[derive(Debug, Clone, Copy)]
pub struct Placement<'a, 'b> {
    /// The evaluated object (evaluated with its wall's [`Evaluated::provides`]).
    pub object: &'b Evaluated<'a>,
    /// Index of its wall.
    pub wall: usize,
    /// Distance of its insertion point along the wall's path, measured from `from`.
    pub at: f64,
    /// Where `at` is measured from (proposal 0026): the start of the path (the default), its
    /// end, or a drawn vertex.
    pub from: Anchor,
    /// Height of the object's z = 0 above the wall's bottom (0: a door on the floor the wall
    /// stands on; a window's sill height for a window drawn from its sill).
    pub height: f64,
    /// Offset of the object across the wall, towards its front (left of the path), added to
    /// its seat (proposal 0004): 0 keeps it where its seat puts it.
    pub offset: f64,
    /// The straight width of the opening in a wall along an arc (its chord; proposal 0013
    /// §4). `None`: the width of the object's void along x. Straight walls ignore it.
    pub width: Option<f64>,
}

impl<'a, 'b> Placement<'a, 'b> {
    /// An object at a distance along its wall, on its seat, at the wall's bottom.
    pub fn new(object: &'b Evaluated<'a>, wall: usize, at: f64) -> Placement<'a, 'b> {
        Placement {
            object,
            wall,
            at,
            from: Anchor::Start,
            height: 0.0,
            offset: 0.0,
            width: None,
        }
    }
}

impl Placement<'_, '_> {
    /// The distance of the object's insertion point from the start of its wall's path
    /// (proposal 0026): `at` as given from the start; from the end, back along the path; or
    /// from a drawn vertex, on the lines as drawn, so that rounding a corner moves nothing
    /// that is placed from the far side of it.
    pub fn distance(&self, wall: &Evaluated<'_>) -> Result<f64, Error> {
        if self.from == Anchor::Start {
            return Ok(self.at);
        }
        let value = wall.ev.eval("path").map_err(err)?;
        let (length, vertices, rounding) = match &value {
            opo_feel::Value::List(points) => {
                let pts: Vec<[f64; 2]> = points
                    .iter()
                    .filter_map(|p| match p.as_list() {
                        Some([x, y, ..]) => Some([x.as_number()?, y.as_number()?]),
                        _ => None,
                    })
                    .collect();
                let mut at = vec![0.0];
                for w in pts.windows(2) {
                    let d = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
                    at.push(at[at.len() - 1] + d);
                }
                (at[at.len() - 1], at, None)
            }
            v => {
                let (curve, r) = opo_feel::curve::Curve::from_value_rounded(v, false)
                    .map_err(|e| Error(format!("path: {e}")))?;
                let vertices = match &r {
                    Some(r) => r.vertices.clone(),
                    None => Vec::new(),
                };
                (curve.length(), vertices, r)
            }
        };
        match self.from {
            Anchor::Start => Ok(self.at),
            Anchor::End => Ok(length - self.at),
            Anchor::Vertex(k) => {
                let drawn = *vertices.get(k).ok_or_else(|| {
                    Error(format!(
                        "an object is placed from vertex {k}, which the path of lines does not have"
                    ))
                })?;
                Ok(match rounding {
                    Some(r) => r.place(drawn + self.at),
                    None => drawn + self.at,
                })
            }
        }
    }
}

/// The wall's shape under its top line (proposal 0019): for each piece of its joined plan
/// shape, the wall's outline in elevation (under the line, level beyond the ends of the path)
/// pulled across the wall, less what lies outside the plan shape.
fn top_line_body(
    plan: &opo_recipe::joins::WallPlan,
    line: &opo_recipe::top_line::TopLine,
    under: Option<&opo_recipe::top_line::TopLine>,
    base: f64,
    pieces: &[(f64, f64, opo_recipe::MultiPolygon<f64>)],
) -> Result<Body, Error> {
    let p0 = plan.path[0];
    let u = opo_recipe::joins::point_at(&plan.path, 0.0).1;
    let n = [-u[1], u[0]];
    let world = |s: f64, t: f64| [p0[0] + u[0] * s + n[0] * t, p0[1] + u[1] * s + n[1] * t];
    let mut bodies = Vec::new();
    for (lo, hi, shape) in pieces.iter().filter(|(_, _, s)| !s.0.is_empty()) {
        let mut b = [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for poly in &shape.0 {
            for c in poly.exterior().coords() {
                let (dx, dy) = (c.x - p0[0], c.y - p0[1]);
                let (s, t) = (dx * u[0] + dy * u[1], dx * n[0] + dy * n[1]);
                b = [b[0].min(s), b[1].max(s), b[2].min(t), b[3].max(t)];
            }
        }
        // The underside: flat at the base, or the bottom line (proposal 0024).
        let mut outline = match under {
            Some(u) => u
                .top_between(b[0], b[1])
                .into_iter()
                .map(|q| [q[0], base + q[1]])
                .collect(),
            None => vec![[b[0], base], [b[1], base]],
        };
        outline.extend(
            line.top_between(b[0], b[1])
                .into_iter()
                .rev()
                .map(|q| [q[0], base + q[1]]),
        );
        // Under a bottom line the lowest piece reaches down to it, below the base if it goes.
        let lo = if under.is_some() && *lo <= base + 1e-9 {
            f64::NEG_INFINITY
        } else {
            *lo
        };
        let outline = opo_recipe::top_line::clip_heights(&outline, lo, *hi);
        if outline.len() < 3 {
            continue;
        }
        let points: Vec<[f64; 3]> = outline
            .iter()
            .map(|q| {
                let w = world(q[0], b[2]);
                [w[0], w[1], q[1]]
            })
            .collect();
        let across = b[3] - b[2];
        let solid = Body::Extrusion {
            outer: opo_recipe::exact::Loop::polygon(&points),
            holes: Vec::new(),
            direction: [n[0] * across, n[1] * across, 0.0],
        };
        // The box of the elevation in plan, less the plan shape.
        let corners = [
            (b[0], b[2]),
            (b[1], b[2]),
            (b[1], b[3]),
            (b[0], b[3]),
            (b[0], b[2]),
        ];
        let boxed = opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
            opo_recipe::LineString::from(
                corners
                    .iter()
                    .map(|(s, t)| {
                        let w = world(*s, *t);
                        (w[0], w[1])
                    })
                    .collect::<Vec<_>>(),
            ),
            vec![],
        )]);
        let outside = opo_recipe::joins::difference_exact(&boxed, shape);
        let body = if outside.0.is_empty() {
            solid
        } else {
            let cutter = Profile::polygons(&outside)
                .extruded(
                    opo_recipe::Plane::Xy,
                    base + under.map_or(0.0, |u| u.min().min(0.0)) - 1.0,
                    base + line.max() + 1.0,
                )
                .ok_or_else(|| Error("a wall could not be extruded".into()))?;
            Body::Difference {
                from: Box::new(solid),
                minus: vec![cutter],
            }
        };
        bodies.push(body);
    }
    Ok(match bodies.len() {
        1 => bodies.pop().expect("one"),
        _ => Body::Union { of: bodies },
    })
}

/// The legs of a wall with a bent path (proposal 0024), each as a wall with a straight path of
/// its own: its plan, its top line measured from the start of the leg and the part of `shape`
/// that belongs to it. A leg that has nothing of the shape is left out.
fn legs_of(
    plan: &opo_recipe::joins::WallPlan,
    line: &opo_recipe::top_line::TopLine,
    shape: &opo_recipe::MultiPolygon<f64>,
) -> Vec<(
    opo_recipe::joins::WallPlan,
    opo_recipe::top_line::TopLine,
    opo_recipe::MultiPolygon<f64>,
)> {
    opo_recipe::top_line::legs(&plan.path, plan.left, plan.thickness)
        .into_iter()
        .filter_map(|leg| {
            let outside = opo_recipe::joins::difference_exact(shape, &leg.region);
            let part = opo_recipe::joins::difference_exact(shape, &outside);
            if part.0.is_empty() {
                return None;
            }
            let mut p = plan.clone();
            p.path = leg.path.to_vec();
            p.top_line = None;
            Some((p, line.shifted(-leg.start), part))
        })
        .collect()
}

/// The shape of a wall with a bent path under its top line (proposal 0024): one solid for each
/// leg, as for a straight wall, over the part of the joined plan shape that belongs to the leg.
/// The line is level over the bends, so the legs meet exactly along their mitre lines.
fn bent_body(
    plan: &opo_recipe::joins::WallPlan,
    line: &opo_recipe::top_line::TopLine,
    under: Option<&opo_recipe::top_line::TopLine>,
    base: f64,
    pieces: &[(f64, f64, opo_recipe::MultiPolygon<f64>)],
) -> Result<Body, Error> {
    let mut bodies = Vec::new();
    for leg in &opo_recipe::top_line::legs(&plan.path, plan.left, plan.thickness) {
        let mut p = plan.clone();
        p.path = leg.path.to_vec();
        p.top_line = None;
        let leg_line = line.shifted(-leg.start);
        let leg_pieces: Vec<_> = pieces
            .iter()
            .map(|(lo, hi, shape)| {
                let outside = opo_recipe::joins::difference_exact(shape, &leg.region);
                (
                    *lo,
                    *hi,
                    opo_recipe::joins::difference_exact(shape, &outside),
                )
            })
            .collect();
        if leg_pieces.iter().all(|(_, _, s)| s.0.is_empty()) {
            continue;
        }
        let leg_under = under.map(|u| u.shifted(-leg.start));
        match top_line_body(&p, &leg_line, leg_under.as_ref(), base, &leg_pieces)? {
            Body::Union { of } if of.is_empty() => {}
            body => bodies.push(body),
        }
    }
    Ok(match bodies.len() {
        1 => bodies.pop().expect("one"),
        _ => Body::Union { of: bodies },
    })
}

/// The solid above the top face of a wall (proposal 0024), to be cut from the wall: a prism that
/// covers the wall's plan shape, its underside the plane, its top higher than the wall can be.
/// `base` is the wall's base, `reach` the height above it of the highest point the wall can
/// have.
fn face_cutter(
    plan: &opo_recipe::joins::WallPlan,
    face: &opo_recipe::top_line::Face,
    shape: &opo_recipe::MultiPolygon<f64>,
    base: f64,
    reach: f64,
) -> Option<Body> {
    let p0 = plan.path[0];
    let u = opo_recipe::joins::point_at(&plan.path, 0.0).1;
    let n = [-u[1], u[0]];
    let mut b = [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for poly in &shape.0 {
        for c in poly.exterior().coords() {
            let (dx, dy) = (c.x - p0[0], c.y - p0[1]);
            let (s, t) = (dx * u[0] + dy * u[1], dx * n[0] + dy * n[1]);
            b = [b[0].min(s), b[1].max(s), b[2].min(t), b[3].max(t)];
        }
    }
    if !b.iter().all(|v| v.is_finite()) {
        return None;
    }
    // A margin, so the faces of the cutter are not those of the wall.
    let b = [b[0] - 0.5, b[1] + 0.5, b[2] - 0.5, b[3] + 0.5];
    let world =
        |s: f64, t: f64, z: f64| [p0[0] + u[0] * s + n[0] * t, p0[1] + u[1] * s + n[1] * t, z];
    let z = |s: f64, t: f64| base + face.at(s, t);
    let (z0, z1) = (z(b[0], b[2]), z(b[0], b[3]));
    let ztop = [z(b[0], b[2]), z(b[0], b[3]), z(b[1], b[2]), z(b[1], b[3])]
        .into_iter()
        .fold(f64::MIN, f64::max)
        .max(base + reach)
        + 1.0;
    // The section at the start of the wall, in the plane across it, pulled along the face.
    let points = [
        world(b[0], b[2], z0),
        world(b[0], b[2], ztop),
        world(b[0], b[3], ztop),
        world(b[0], b[3], z1),
    ];
    let along = b[1] - b[0];
    let rise = along * face.slope_along.to_radians().tan();
    Some(Body::Extrusion {
        outer: opo_recipe::exact::Loop::polygon(&points),
        holes: Vec::new(),
        direction: [u[0] * along, u[1] * along, rise],
    })
}

/// `body` less `cutter`: a difference joins the cutter to those it has; a union of
/// differences (the legs of a bent wall under its top line) is cut part by part.
fn cut_from(body: Body, cutter: Body) -> Body {
    match body {
        Body::Difference { from, mut minus } => {
            minus.push(cutter);
            Body::Difference { from, minus }
        }
        Body::Union { of } if of.iter().any(|b| matches!(b, Body::Difference { .. })) => {
            Body::Union {
                of: of
                    .into_iter()
                    .map(|b| cut_from(b, cutter.clone()))
                    .collect(),
            }
        }
        other => Body::Difference {
            from: Box::new(other),
            minus: vec![cutter],
        },
    }
}

/// The parts of the plan, along the wall, where its top line is not above `level` (from the
/// wall's base): strips across the wall to take from its layers when it is cut at that height.
fn top_line_gaps(
    plan: &opo_recipe::joins::WallPlan,
    line: &opo_recipe::top_line::TopLine,
    level: f64,
    shape: &opo_recipe::MultiPolygon<f64>,
) -> opo_recipe::MultiPolygon<f64> {
    let (s0, s1, _) = shape_extent(plan, shape);
    let above = line.above(level, s0, s1);
    let mut gaps = Vec::new();
    let mut at = s0;
    for [a, b] in above.iter().copied().chain([[s1, s1]]) {
        if a - at > 1e-9 {
            gaps.push([at, a]);
        }
        at = b;
    }
    strips(plan, &gaps, shape)
}

/// The parts of the plan, along the wall, where its bottom line is above `level` (from the
/// wall's base): a wall cut at that height is not there (proposal 0024).
fn bottom_line_gaps(
    plan: &opo_recipe::joins::WallPlan,
    line: &opo_recipe::top_line::TopLine,
    level: f64,
    shape: &opo_recipe::MultiPolygon<f64>,
) -> opo_recipe::MultiPolygon<f64> {
    let (s0, s1, _) = shape_extent(plan, shape);
    strips(plan, &line.above(level, s0, s1), shape)
}

/// The height of the top face above the wall's base at a point of the plan. The face is one
/// plane, in the frame of the first leg of the path (proposal 0024).
fn face_at_point(path: &[[f64; 2]], face: &opo_recipe::top_line::Face, at: [f64; 2]) -> f64 {
    let p0 = path[0];
    let u = opo_recipe::joins::point_at(path, 0.0).1;
    let (dx, dy) = (at[0] - p0[0], at[1] - p0[1]);
    face.at(dx * u[0] + dy * u[1], -dx * u[1] + dy * u[0])
}

/// The part of the plan where the top face is not above `level` (from the wall's base): a half
/// plane, cut from the layers of a wall cut at that height (proposal 0024).
fn face_gaps(
    plan: &opo_recipe::joins::WallPlan,
    face: &opo_recipe::top_line::Face,
    level: f64,
) -> opo_recipe::MultiPolygon<f64> {
    let p0 = plan.path[0];
    let u = opo_recipe::joins::point_at(&plan.path, 0.0).1;
    let n = [-u[1], u[0]];
    let big = 1e4;
    let corners = [(-big, -big), (big, -big), (big, big), (-big, big)];
    let f = |c: (f64, f64)| face.at(c.0, c.1) - level;
    // Keep what is at or below the level (Sutherland-Hodgman against one half plane).
    let mut out: Vec<(f64, f64)> = Vec::new();
    for i in 0..4 {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        let (fa, fb) = (f(a), f(b));
        if fa <= 0.0 {
            out.push(a);
        }
        if (fa <= 0.0) != (fb <= 0.0) {
            let t = fa / (fa - fb);
            out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    if out.len() < 3 {
        return opo_recipe::MultiPolygon(Vec::new());
    }
    let mut ring: Vec<(f64, f64)> = out
        .iter()
        .map(|(s, t)| (p0[0] + u[0] * s + n[0] * t, p0[1] + u[1] * s + n[1] * t))
        .collect();
    ring.push(ring[0]);
    opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
        opo_recipe::LineString::from(ring),
        vec![],
    )])
}

/// The extent of a wall's plan shape along its path (first and last distance) and across it.
fn shape_extent(
    plan: &opo_recipe::joins::WallPlan,
    shape: &opo_recipe::MultiPolygon<f64>,
) -> (f64, f64, f64) {
    let p0 = plan.path[0];
    let u = opo_recipe::joins::point_at(&plan.path, 0.0).1;
    let n = [-u[1], u[0]];
    let (mut s0, mut s1, mut across) = (f64::INFINITY, f64::NEG_INFINITY, 0.0f64);
    for poly in &shape.0 {
        for c in poly.exterior().coords() {
            let (dx, dy) = (c.x - p0[0], c.y - p0[1]);
            let (s, t) = (dx * u[0] + dy * u[1], dx * n[0] + dy * n[1]);
            s0 = s0.min(s);
            s1 = s1.max(s);
            across = across.max(t.abs());
        }
    }
    (s0, s1, across)
}

/// Strips across the wall over the given ranges of distance along its path.
fn strips(
    plan: &opo_recipe::joins::WallPlan,
    gaps: &[[f64; 2]],
    shape: &opo_recipe::MultiPolygon<f64>,
) -> opo_recipe::MultiPolygon<f64> {
    let p0 = plan.path[0];
    let u = opo_recipe::joins::point_at(&plan.path, 0.0).1;
    let n = [-u[1], u[0]];
    let (s0, s1, across) = shape_extent(plan, shape);
    let world = |s: f64, t: f64| {
        let q = [p0[0] + u[0] * s + n[0] * t, p0[1] + u[1] * s + n[1] * t];
        (q[0], q[1])
    };
    let across = across + 1.0;
    opo_recipe::MultiPolygon(
        gaps.iter()
            .map(|[a, b]| {
                // A gap that reaches the end of the shape runs on past it, so no sliver stays.
                let a = if (a - s0).abs() < 1e-12 { a - 1.0 } else { *a };
                let b = if (b - s1).abs() < 1e-12 { b + 1.0 } else { *b };
                opo_recipe::Polygon::new(
                    opo_recipe::LineString::from(vec![
                        world(a, -across),
                        world(b, -across),
                        world(b, across),
                        world(a, across),
                        world(a, -across),
                    ]),
                    vec![],
                )
            })
            .collect(),
    )
}

/// Join walls and place objects in them: walls are joined in plan (proposal 0006), each made
/// one solid from its base to its top, each object's opening is cut out of its wall, and each
/// object's parts, plan symbols and plan cut (at `lod`) are placed in the world. Heights
/// are measured from the storey the walls were evaluated on ([`Context`]).
pub fn build_scene(
    walls: &[&Evaluated<'_>],
    objects: &[Placement<'_, '_>],
    lod: Lod,
) -> Result<Scene, Error> {
    build_scene_with_joins(walls, objects, lod, &[])
}

/// [`build_scene`] with the application's choice of how walls meet at some wall ends
/// (proposal 0009): `none`, `mitre` or `butt`. The wall placed first in `walls` runs through
/// at a butt.
pub fn build_scene_with_joins(
    walls: &[&Evaluated<'_>],
    objects: &[Placement<'_, '_>],
    lod: Lod,
    joins: &[opo_recipe::joins::JoinOverride],
) -> Result<Scene, Error> {
    build_scene_with_elements(walls, objects, &[], lod, joins, &[])
}

/// [`build_scene_with_joins`] with the other elements of the scene: slabs, columns and the
/// like (proposal 0011). Where elements share space, one keeps it and the other loses it,
/// layer by layer, by the table of the proposal ([`cuts`]); each wall's cut layers are in
/// [`SceneWall::cut`] and each other element's in [`Scene::elements`]. A wall that loses
/// something is cut in its solid too. `others` must be passed in a stable order: where the
/// table says "the one listed first", that is the one first in `others`. `whole` lists pairs
/// that the application wants left whole, as positions in the list of all elements: the
/// walls first, then `others`.
///
/// An element whose layers are not prisms (an arc, a slope) is left whole and cuts nothing;
/// sloped slabs and roofs are a later slice. Walls along arcs are left whole too.
pub fn build_scene_with_elements(
    walls: &[&Evaluated<'_>],
    objects: &[Placement<'_, '_>],
    others: &[&Evaluated<'_>],
    lod: Lod,
    joins: &[opo_recipe::joins::JoinOverride],
    whole: &[(usize, usize)],
) -> Result<Scene, Error> {
    build(walls, objects, others, lod, joins, whole, None)
}

/// One region of a plan or section drawn through a scene (see [`scene_drawing`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnRegion {
    /// The element it belongs to, as a position in the list of all elements: the walls first,
    /// then the other elements, then the hosted objects, each in the order given.
    pub element: usize,
    /// The layer of that element, in the order of its model (a wall's front to back), or for
    /// a hosted object the part, in the order of its model.
    pub layer: usize,
    /// The layer's material key.
    pub material: Option<String>,
    /// Whether the layer is core (proposal 0011); a hosted object's parts are.
    pub core: bool,
    /// What the plane cuts of the layer after the cuts between elements, in the drawing's
    /// coordinates ([`cuts::DrawingCut`]): `(y, z)` for a section `x = c`, `(x, z)` for a
    /// section `y = c`, `(x, y)` for a plan. Heights are measured from the storey.
    pub region: opo_recipe::MultiPolygon<f64>,
}

/// What a plan or a vertical section cuts through a scene (proposal 0011, spec §4 "Joins merge
/// by material"): the scene is built as [`build_scene_with_elements`] builds it, the layers of
/// walls, slabs, columns and roofs are cut against each other, the openings are taken out of
/// the walls, and each layer that the plane passes through gives one region. Regions come in
/// the order of the elements and their layers; merge them by material to draw them
/// ([`cuts::merge_by_material`]). Where layers of different materials overlap and stay whole,
/// the overlap is drawn as part of one of them only, by the drawing order of proposal 0023
/// ([`cuts::in_drawing_order`]).
///
/// A wall under a top line or a top face, or over a bottom line (proposals 0019, 0024), is cut
/// and drawn by its true shape. Where a section runs square across a straight leg of a wall
/// through one of its openings, the wall is drawn from its own section ([`SceneWall::section`]):
/// the layers that wrap turn under the head and over the sill and stop on a frame (proposal
/// 0010), and an arched head is drawn arched. Likewise a plan at the walls' own cut height
/// (`view.cut_height`) draws a wall whose layers wrap from its layers in plan
/// ([`SceneWall::layers`]), wrapped round the sides of its openings. What the other elements
/// took from such a wall is then taken out of it. Elsewhere layers are cut square at
/// openings, and an opening is taken out as the box round it.
///
/// In a section, the hosted objects (doors, windows) are drawn too: each part of the object's
/// model (at `lod`) that the plane cuts, with the part's material. A part whose solid is not
/// made of straight-edged extrusions (a curved or subtracted solid) is left out. A plan draws
/// no hosted objects; their plan symbols are drawn by `opo scene`. A wall along an arc is drawn from its plan as joined, flat between
/// its bottom and top, and an element whose layers are not straight-edged solids (an arc) is
/// left out.
#[allow(clippy::too_many_arguments)]
pub fn scene_drawing(
    walls: &[&Evaluated<'_>],
    objects: &[Placement<'_, '_>],
    others: &[&Evaluated<'_>],
    lod: Lod,
    joins: &[opo_recipe::joins::JoinOverride],
    whole: &[(usize, usize)],
    plane: cuts::DrawingCut,
) -> Result<Vec<DrawnRegion>, Error> {
    use opo_recipe::BooleanOps;
    let mut layers = Vec::new();
    let scene = build(walls, objects, others, lod, joins, whole, Some(&mut layers))?;
    let mut out: Vec<DrawnRegion> = Vec::new();
    // Walls drawn from their own section or plan: what the other elements took from each.
    let mut own: Vec<Option<Own>> = scene
        .walls
        .iter()
        .zip(walls)
        .map(|(w, ev)| match plane {
            cuts::DrawingCut::Plan(z) => {
                let wraps = opo_recipe::wrap::layer_wraps(&ev.ev)
                    .iter()
                    .any(|x| *x != opo_recipe::wrap::Wrap::None);
                let at_cut = (opo_recipe::derive::cut_height(&ev.ev) - z).abs() < 1e-9;
                (wraps && at_cut && w.section.is_some()).then_some(Own::Plan)
            }
            _ => w
                .section
                .as_ref()
                .and_then(|s| across_opening(s, plane))
                .map(|(at, to)| Own::Across(at, to)),
        })
        .collect();
    let mut lost: Vec<opo_recipe::MultiPolygon<f64>> =
        vec![opo_recipe::MultiPolygon(Vec::new()); scene.walls.len()];
    let core: std::collections::HashMap<(usize, usize), bool> = layers
        .iter()
        .map(|d| ((d.element, d.layer), d.core))
        .collect();
    for d in layers {
        let region = d.cut.drawn(plane);
        if let (Some(Some(_)), Some(w)) = (own.get(d.element), &d.whole) {
            let taken = w.drawn(plane).difference(&region);
            lost[d.element] = lost[d.element].union(&taken);
            continue;
        }
        if !region.0.is_empty() {
            out.push(DrawnRegion {
                element: d.element,
                layer: d.layer,
                material: d.material,
                core: d.core,
                region,
            });
        }
    }
    for (i, w) in scene.walls.iter().enumerate() {
        let (areas, to_drawing): (_, ToDrawing) = match own[i].take() {
            None => continue,
            Some(Own::Across(at, to)) => (w.section(at), to),
            Some(Own::Plan) => (w.layers.clone(), Box::new(|q| q)),
        };
        for (k, (area, material)) in areas.into_iter().enumerate() {
            let Some(mp) = area.to_polygons() else {
                continue;
            };
            let moved = opo_recipe::MultiPolygon(
                mp.0.iter()
                    .map(|p| {
                        let ring = |r: &opo_recipe::LineString<f64>| {
                            opo_recipe::LineString::from(
                                r.coords()
                                    .map(|c| {
                                        let q = to_drawing([c.x, c.y]);
                                        (q[0], q[1])
                                    })
                                    .collect::<Vec<_>>(),
                            )
                        };
                        opo_recipe::Polygon::new(
                            ring(p.exterior()),
                            p.interiors().iter().map(ring).collect(),
                        )
                    })
                    .collect(),
            );
            let region = if lost[i].0.is_empty() {
                moved
            } else {
                opo_recipe::joins::difference_exact(&moved, &lost[i])
            };
            if !region.0.is_empty() {
                out.push(DrawnRegion {
                    element: i,
                    layer: k,
                    material,
                    core: core.get(&(i, k)).copied().unwrap_or(true),
                    region,
                });
            }
        }
    }
    // The hosted objects in a section: each part that the plane cuts.
    if !matches!(plane, cuts::DrawingCut::Plan(_)) {
        let first = walls.len() + others.len();
        for (k, o) in scene.objects.iter().enumerate() {
            for (l, part) in o.parts.iter().enumerate() {
                let Some(solids) = opo_recipe::convex::from_body(&part.body) else {
                    continue;
                };
                let cut = cuts::CutLayer {
                    pieces: Vec::new(),
                    volume: 0.0,
                    solids: Some(solids),
                    beaten_by: Vec::new(),
                };
                let region = cut.drawn(plane);
                if !region.0.is_empty() {
                    out.push(DrawnRegion {
                        element: first + k,
                        layer: l,
                        material: part.material.clone(),
                        core: true,
                        region,
                    });
                }
            }
        }
    }
    // Where parts of different materials overlap and stay whole, the overlap goes to one of
    // them: core before finish, then the element listed first (proposal 0023).
    let order: Vec<cuts::ToDraw<Option<String>>> = out
        .iter()
        .map(|r| cuts::ToDraw {
            material: r.material.clone(),
            core: r.core,
            element: r.element,
            region: r.region.clone(),
        })
        .collect();
    for (r, (_, region)) in out.iter_mut().zip(cuts::in_drawing_order(&order)) {
        r.region = region;
    }
    out.retain(|r| !r.region.0.is_empty());
    out.sort_by_key(|r| (r.element, r.layer));
    Ok(out)
}

/// Where two plan regions overlap, keeping their own corners.
fn meet(
    a: &opo_recipe::MultiPolygon<f64>,
    b: &opo_recipe::MultiPolygon<f64>,
) -> opo_recipe::MultiPolygon<f64> {
    let outside = opo_recipe::joins::difference_exact(a, b);
    opo_recipe::joins::difference_exact(a, &outside)
}

/// The exact solid of one layer of a wall under a top line or a top face, or over a bottom line,
/// built as the wall's own solid is: `region` is the layer's plan area. `None` for an empty
/// region.
fn shaped_layer_body(
    plan: &opo_recipe::joins::WallPlan,
    top_line: Option<&opo_recipe::top_line::TopLine>,
    bottom_line: Option<&opo_recipe::top_line::TopLine>,
    face: Option<&opo_recipe::top_line::Face>,
    region: &opo_recipe::MultiPolygon<f64>,
) -> Result<Option<Body>, Error> {
    if region.0.is_empty() {
        return Ok(None);
    }
    let bottom = plan.bottom;
    let body = if top_line.is_some() || bottom_line.is_some() {
        let pieces = vec![(bottom, plan.top, region.clone())];
        let line = top_line
            .cloned()
            .unwrap_or_else(|| opo_recipe::top_line::TopLine::flat(plan.top - bottom));
        if plan.path.len() > 2 {
            bent_body(plan, &line, bottom_line, bottom, &pieces)?
        } else {
            top_line_body(plan, &line, bottom_line, bottom, &pieces)?
        }
    } else {
        match elements::extruded(region, bottom, plan.top) {
            Some(b) => b,
            None => return Ok(None),
        }
    };
    Ok(Some(match face {
        Some(f) => match face_cutter(plan, f, region, bottom, plan.top - bottom) {
            Some(cutter) => cut_from(body, cutter),
            None => body,
        },
        None => body,
    }))
}

/// Places a point of a wall's own section or plan in a drawing.
type ToDrawing = Box<dyn Fn([f64; 2]) -> [f64; 2]>;

/// How a wall is drawn from what the scene already gives for it.
enum Own {
    /// From its own section across it at a distance along its path; the function places a
    /// point of that section (height, offset from the path) in the drawing.
    Across(f64, ToDrawing),
    /// From its layers in plan where the plan cuts it ([`SceneWall::layers`]).
    Plan,
}

/// Whether a point lies inside a region (by the even-odd rule over all its rings).
fn contains(region: &opo_recipe::MultiPolygon<f64>, p: [f64; 2]) -> bool {
    let mut inside = false;
    for poly in &region.0 {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            let pts: Vec<_> = ring.coords().collect();
            for w in pts.windows(2) {
                let (a, b) = (w[0], w[1]);
                if (a.y > p[1]) != (b.y > p[1])
                    && p[0] < a.x + (p[1] - a.y) * (b.x - a.x) / (b.y - a.y)
                {
                    inside = !inside;
                }
            }
        }
    }
    inside
}

/// Where a section runs square across a straight leg of a wall through one of its openings:
/// the distance along the wall's path, and how a point of the wall's own section (height,
/// offset from the path) lies in the drawing. `None` for a plan, a section that runs along
/// or aslant the wall, one that meets the wall near a bend, and one that misses its openings.
fn across_opening(s: &WallSection, plane: cuts::DrawingCut) -> Option<(f64, ToDrawing)> {
    let (c, axis) = match plane {
        cuts::DrawingCut::SectionX(c) => (c, 0),
        cuts::DrawingCut::SectionY(c) => (c, 1),
        cuts::DrawingCut::Plan(_) => return None,
    };
    for leg in opo_recipe::top_line::legs(&s.path, s.left, s.thickness) {
        let [a0, a1] = leg.path;
        let len = (a1[0] - a0[0]).hypot(a1[1] - a0[1]);
        if len < 1e-9 {
            continue;
        }
        let u = [(a1[0] - a0[0]) / len, (a1[1] - a0[1]) / len];
        // Square across: the leg runs along the plane's normal.
        if (u[axis].abs() - 1.0).abs() > 1e-9 {
            continue;
        }
        let along = (c - a0[axis]) * u[axis];
        if along <= 0.0 || along >= len {
            continue;
        }
        let at = leg.start + along;
        let p = [a0[0] + u[0] * along, a0[1] + u[1] * along];
        let n = [-u[1], u[0]];
        // The whole width of the wall there belongs to this leg (not near a mitre).
        let inside = [s.left, s.left - s.thickness]
            .iter()
            .all(|o| contains(&leg.region, [p[0] + n[0] * o, p[1] + n[1] * o]));
        if !inside || !s.voids.iter().any(|(r, _)| r[0] < at && at < r[1]) {
            continue;
        }
        let across = 1 - axis;
        let (base, dir) = (p[across], n[across]);
        return Some((at, Box::new(move |q: [f64; 2]| [base + q[1] * dir, q[0]])));
    }
    None
}

/// A layer of an element after the cuts, kept for a drawing.
struct DrawnLayer {
    /// Position in the list of all elements (walls first).
    element: usize,
    /// The layer of that element.
    layer: usize,
    /// What is left of it.
    cut: cuts::CutLayer,
    /// Its material key.
    material: Option<String>,
    /// Whether the layer is core (proposal 0011), for the drawing order (proposal 0023).
    core: bool,
    /// For a wall's layer: the layer before the cuts, with the openings taken out.
    whole: Option<cuts::CutLayer>,
}

/// Pieces as a cut layer, for drawing.
fn as_cut(pieces: Vec<elements::Piece>, beaten_by: Vec<(usize, usize)>) -> cuts::CutLayer {
    cuts::CutLayer {
        volume: elements::volume(&pieces),
        pieces,
        solids: None,
        beaten_by,
    }
}

/// Convex solids less the openings (as prisms).
fn without_voids(
    mut left: Vec<opo_recipe::convex::Convex>,
    voids: &[elements::Void],
) -> Vec<opo_recipe::convex::Convex> {
    for (foot, a, b) in voids {
        for v in cuts::region_solids(foot, *a, *b) {
            left = left.iter().flat_map(|p| p.minus(&v)).collect();
        }
    }
    left
}

/// [`build_scene_with_elements`], also keeping each layer after the cuts in `drawn` when it is
/// given (then the cuts are run even with no element other than walls).
#[allow(clippy::too_many_arguments)]
fn build(
    walls: &[&Evaluated<'_>],
    objects: &[Placement<'_, '_>],
    others: &[&Evaluated<'_>],
    lod: Lod,
    joins: &[opo_recipe::joins::JoinOverride],
    whole: &[(usize, usize)],
    drawn: Option<&mut Vec<DrawnLayer>>,
) -> Result<Scene, Error> {
    let mut plans = walls
        .iter()
        .map(|w| opo_recipe::joins::WallPlan::from_evaluation(&w.ev))
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    // Top lines (proposal 0019). For the joins a wall with one is as high as its highest
    // point.
    let mut top_lines: Vec<Option<opo_recipe::top_line::TopLine>> = vec![None; walls.len()];
    // Bottom lines and top faces (proposal 0024).
    let mut bottom_lines: Vec<Option<opo_recipe::top_line::TopLine>> = vec![None; walls.len()];
    let mut faces: Vec<Option<opo_recipe::top_line::Face>> = vec![None; walls.len()];
    let mut notes: Vec<Vec<String>> = vec![Vec::new(); walls.len()];
    for (i, w) in walls.iter().enumerate() {
        // A corner radius that did not fit (proposal 0026).
        if let Ok(v @ opo_feel::Value::Context(_)) = w.ev.eval("path") {
            if let Ok((_, Some(r))) = opo_feel::curve::Curve::from_value_rounded(&v, false) {
                notes[i].extend(r.notes());
            }
        }
        let flat = plans[i].top - plans[i].bottom;
        match opo_recipe::top_line::TopLine::from_evaluation(&w.ev, &plans[i]) {
            Ok(Some(t)) if plans[i].bottom.is_finite() => {
                plans[i].top = plans[i].bottom + t.max();
                // The joins read a line along one straight segment; a bent wall joins as high
                // as its highest point.
                if plans[i].path.len() == 2 {
                    plans[i].top_line = Some(t.clone());
                }
                top_lines[i] = Some(t);
            }
            Ok(_) => {}
            Err(note) => notes[i].push(note),
        }
        if !plans[i].bottom.is_finite() {
            continue;
        }
        match opo_recipe::top_line::TopLine::bottom_from_evaluation(&w.ev, &plans[i]) {
            Ok(Some(b)) => {
                let top = top_lines[i]
                    .clone()
                    .unwrap_or_else(|| opo_recipe::top_line::TopLine::flat(flat));
                if b.rises_above(&top) {
                    notes[i].push("the bottom line is above the top of the wall; the wall keeps its flat bottom".into());
                } else {
                    bottom_lines[i] = Some(b);
                }
            }
            Ok(None) => {}
            Err(note) => notes[i].push(note),
        }
        match opo_recipe::top_line::Face::from_evaluation(&w.ev, &plans[i]) {
            Ok(f) => faces[i] = f,
            Err(note) => notes[i].push(note),
        }
    }
    // Walls joined end to end where a wall runs along an arc (proposal 0013 §5): exact lines and
    // arcs. Any other meeting with a wall along an arc is refused. The other walls are joined
    // among themselves.
    let mut arc_joins = opo_recipe::curve_join::join_arcs(&plans, joins).map_err(err)?;
    let straight: Vec<usize> = (0..plans.len())
        .filter(|i| plans[*i].curve.is_none() && arc_joins[*i].is_none())
        .collect();
    let straight_plans: Vec<_> = straight.iter().map(|i| plans[*i].clone()).collect();
    let straight_joins: Vec<_> = joins
        .iter()
        .filter_map(|o| {
            straight
                .iter()
                .position(|i| *i == o.wall)
                .map(|wall| opo_recipe::joins::JoinOverride { wall, ..*o })
        })
        .collect();
    let mut joined_straight =
        opo_recipe::joins::join_with(&straight_plans, &straight_joins).into_iter();
    let mut joined: Vec<opo_recipe::joins::JoinedWall> = (0..plans.len())
        .map(|i| {
            if let Some(a) = &arc_joins[i] {
                a.joined.clone()
            } else if plans[i].curve.is_none() {
                joined_straight.next().expect("one join per straight wall")
            } else {
                opo_recipe::joins::JoinedWall {
                    meetings: Vec::new(),
                    shape: opo_recipe::MultiPolygon(Vec::new()),
                    layers: Vec::new(),
                    pieces: Vec::new(),
                }
            }
        })
        .collect();
    // Walls that meet a wall along an arc other than end to end (T joins, crossings).
    opo_recipe::curve_join::join_tees(&plans, joins, &mut joined, &mut arc_joins).map_err(err)?;
    let num = |w: &Evaluated<'_>, k: &str| -> Result<f64, Error> {
        w.value(k)?
            .as_f64()
            .ok_or_else(|| Error(format!("the wall's {k} is not a number")))
    };
    let mut scene_walls = Vec::new();
    // Layer areas in plan, kept as polygons until every opening is cut, then handed over
    // finished (opo-rs#68).
    let mut layer_areas = Vec::new();
    for (wi, (w, j)) in walls.iter().zip(&joined).enumerate() {
        let (bottom, top) = (num(w, "bottom")?, num(w, "top")?);
        if plans[wi].curve.is_some() {
            let outline = match &arc_joins[wi] {
                Some(a) => a.outline.clone(),
                None => exact_profile(w, "outline")?,
            };
            let body = outline
                .extruded(opo_recipe::Plane::Xy, bottom, top)
                .ok_or_else(|| Error("a wall could not be extruded".into()))?;
            scene_walls.push(SceneWall {
                body,
                layers: Vec::new(),
                cut: Vec::new(),
                section: None,
                notes: std::mem::take(&mut notes[wi]),
            });
            layer_areas.push(Vec::new());
            continue;
        }
        // One extrusion per height range where its joins differ (opo-rs#76).
        let extrude = |shape: &opo_recipe::MultiPolygon<f64>, lo: f64, hi: f64| {
            Profile::polygons(shape)
                .extruded(opo_recipe::Plane::Xy, lo, hi)
                .ok_or_else(|| Error("a wall could not be extruded".into()))
        };
        let mut bodies = j
            .pieces
            .iter()
            .filter(|(_, _, shape)| !shape.0.is_empty())
            .map(|(lo, hi, shape)| extrude(shape, *lo, *hi))
            .collect::<Result<Vec<_>, _>>()?;
        let lined = top_lines[wi].is_some() || bottom_lines[wi].is_some();
        let body = match (lined, bodies.len()) {
            (true, _) => {
                let pieces: Vec<_> = if j.pieces.is_empty() {
                    vec![(bottom, plans[wi].top, j.shape.clone())]
                } else {
                    j.pieces.clone()
                };
                let line = top_lines[wi]
                    .clone()
                    .unwrap_or_else(|| opo_recipe::top_line::TopLine::flat(plans[wi].top - bottom));
                if plans[wi].path.len() > 2 {
                    bent_body(
                        &plans[wi],
                        &line,
                        bottom_lines[wi].as_ref(),
                        bottom,
                        &pieces,
                    )?
                } else {
                    top_line_body(
                        &plans[wi],
                        &line,
                        bottom_lines[wi].as_ref(),
                        bottom,
                        &pieces,
                    )?
                }
            }
            (false, 0) => extrude(&j.shape, bottom, top)?,
            (false, 1) => bodies.pop().expect("one"),
            _ => Body::Union { of: bodies },
        };
        // A top cut by a face (proposal 0024): the lower of the face and the top.
        let body = match &faces[wi] {
            Some(f) => match face_cutter(&plans[wi], f, &j.shape, bottom, plans[wi].top - bottom) {
                Some(cutter) => cut_from(body, cutter),
                None => body,
            },
            None => body,
        };
        scene_walls.push(SceneWall {
            body,
            layers: Vec::new(),
            cut: Vec::new(),
            section: None,
            notes: std::mem::take(&mut notes[wi]),
        });
        let mut areas: Vec<_> = j
            .layers
            .iter()
            .map(|(s, m, _)| (s.clone(), m.clone()))
            .collect();
        // A plan cut at z shows the wall only where its top line is above z (proposal 0019), its
        // bottom line below z and its top face above z (proposal 0024).
        let level = opo_recipe::derive::cut_height(&w.ev) - bottom;
        let mut cut_away = opo_recipe::MultiPolygon(Vec::new());
        if let Some(t) = &top_lines[wi] {
            if plans[wi].path.len() > 2 {
                for (leg_plan, leg_line, shape) in legs_of(&plans[wi], t, &j.shape) {
                    cut_away
                        .0
                        .extend(top_line_gaps(&leg_plan, &leg_line, level, &shape).0);
                }
            } else {
                cut_away
                    .0
                    .extend(top_line_gaps(&plans[wi], t, level, &j.shape).0);
            }
        }
        if let Some(b) = &bottom_lines[wi] {
            if plans[wi].path.len() > 2 {
                for (leg_plan, leg_line, shape) in legs_of(&plans[wi], b, &j.shape) {
                    cut_away
                        .0
                        .extend(bottom_line_gaps(&leg_plan, &leg_line, level, &shape).0);
                }
            } else {
                cut_away
                    .0
                    .extend(bottom_line_gaps(&plans[wi], b, level, &j.shape).0);
            }
        }
        if let Some(f) = &faces[wi] {
            cut_away.0.extend(face_gaps(&plans[wi], f, level).0);
        }
        if !cut_away.0.is_empty() {
            for (a, _) in &mut areas {
                for piece in &cut_away.0 {
                    let piece = opo_recipe::MultiPolygon(vec![piece.clone()]);
                    *a = opo_recipe::joins::difference_exact(a, &piece);
                }
            }
        }
        layer_areas.push(areas);
    }
    // Openings that layers may wrap round (proposal 0010): wall, footprint, origin and direction
    // of the wall there, and the range across the wall of the object's frame, if it has one
    // (the return stops on it).
    type Opening = (
        usize,
        opo_recipe::MultiPolygon<f64>,
        [f64; 2],
        [f64; 2],
        Option<[f64; 2]>,
    );
    // The voids of each wall as a section sees them (proposal 0010).
    let mut section_voids: Vec<Vec<([f64; 2], opo_recipe::wrap::SectionVoid)>> =
        vec![Vec::new(); walls.len()];
    let mut openings: Vec<Opening> = Vec::new();
    // The openings as prisms, for the cuts between elements.
    let mut void_boxes: Vec<Vec<elements::Void>> = vec![Vec::new(); walls.len()];
    let mut scene_objects = Vec::new();
    let mut curved_openings: Vec<Vec<(opo_recipe::chord::Chord, f64, f64)>> =
        vec![Vec::new(); walls.len()];
    for p in objects {
        let mut opening = None;
        let wall = walls.get(p.wall).ok_or_else(|| {
            Error(format!(
                "an object names wall {}, which is not in the scene",
                p.wall
            ))
        })?;
        let host = wall.provides()?;
        let at = p.distance(wall)?;
        let (wall_front, wall_back) = (
            plans[p.wall].left,
            plans[p.wall].left - plans[p.wall].thickness,
        );
        let lift = num(wall, "bottom")? + p.height;
        let raw_void = p.object.void()?;
        // In a wall along an arc the opening is a chord (proposal 0013 §4).
        let chord = match &plans[p.wall].curve {
            Some(curve) => {
                let width = p
                    .width
                    .or_else(|| {
                        raw_void
                            .as_ref()
                            .and_then(opo_recipe::chord::bounds)
                            .map(|(lo, hi)| hi[0] - lo[0])
                    })
                    .ok_or_else(|| {
                        Error(
                            "an object without a void needs a width in a wall along an arc".into(),
                        )
                    })?;
                Some(opo_recipe::chord::chord(curve, at, width).map_err(err)?)
            }
            None => None,
        };
        let host = match &chord {
            Some(c) => opo_recipe::chord::on_chord_plane(&host, c),
            None => host,
        };
        let seat = p.object.seat(&host) + p.offset;
        let (o, d) = match &chord {
            Some(c) => (c.middle, c.direction),
            None => opo_recipe::joins::point_at(&plans[p.wall].path, at),
        };
        let place = move |q: [f64; 3]| {
            let y = q[1] + seat;
            [
                o[0] + q[0] * d[0] - y * d[1],
                o[1] + q[0] * d[1] + y * d[0],
                q[2] + lift,
            ]
        };
        let placed_void = raw_void.as_ref().map(|v| match &chord {
            // Parallel sides, run on along y until they pass right through the wall.
            Some(c) => opo_recipe::chord::extend_along_y(v, c.sagitta.abs() + 0.01).mapped(&place),
            None => v.mapped(&place),
        });
        // An opening that reaches past the top line is cut off there (proposal 0019).
        if let (Some(t), Some(void)) = (&top_lines[p.wall], &placed_void)
            && chord.is_none()
            && let Some((lo, hi)) = opo_recipe::chord::bounds(void)
        {
            let along = [lo[0], hi[0]]
                .iter()
                .flat_map(|x| [lo[1], hi[1]].map(|y| at + (x - o[0]) * d[0] + (y - o[1]) * d[1]))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                    (a.min(v), b.max(v))
                });
            let base = num(wall, "bottom")?;
            let line = base + t.min_between(along.0, along.1);
            if hi[2] > line + 1e-9 {
                scene_walls[p.wall].notes.push(format!(
                    "an opening between {:.3} m and {:.3} m along the wall reaches {:.3} m, past the top line ({:.3} m at its lowest there): it is cut off at the line",
                    along.0, along.1, hi[2], line
                ));
            }
        }
        // An opening that reaches past the face, or below the bottom line, is cut off there
        // (proposal 0024).
        if (faces[p.wall].is_some() || bottom_lines[p.wall].is_some())
            && chord.is_none()
            && let Some(void) = &placed_void
            && let Some((lo, hi)) = opo_recipe::chord::bounds(void)
        {
            let along = [lo[0], hi[0]]
                .iter()
                .flat_map(|x| [lo[1], hi[1]].map(|y| at + (x - o[0]) * d[0] + (y - o[1]) * d[1]))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                    (a.min(v), b.max(v))
                });
            let base = num(wall, "bottom")?;
            if let Some(f) = &faces[p.wall] {
                let (left, right) = (
                    plans[p.wall].left,
                    plans[p.wall].left - plans[p.wall].thickness,
                );
                let low = [along.0, along.1]
                    .iter()
                    .flat_map(|s| {
                        let (pt, dir) = opo_recipe::joins::point_at(&plans[p.wall].path, *s);
                        [left, right].map(|n| {
                            let at = [pt[0] - dir[1] * n, pt[1] + dir[0] * n];
                            base + face_at_point(&plans[p.wall].path, f, at)
                        })
                    })
                    .fold(f64::INFINITY, f64::min);
                if hi[2] > low + 1e-9 {
                    scene_walls[p.wall].notes.push(format!(
                        "an opening between {:.3} m and {:.3} m along the wall reaches {:.3} m, past the top face ({:.3} m at its lowest there): it is cut off at the face",
                        along.0, along.1, hi[2], low
                    ));
                }
            }
            if let Some(b) = &bottom_lines[p.wall] {
                let line = base + b.max_between(along.0, along.1);
                if lo[2] < line - 1e-9 {
                    scene_walls[p.wall].notes.push(format!(
                        "an opening between {:.3} m and {:.3} m along the wall starts at {:.3} m, below the bottom line ({:.3} m at its highest there): it is cut off at the line",
                        along.0, along.1, lo[2], line
                    ));
                }
            }
        }
        if let Some(void) = placed_void.clone() {
            let w = &mut scene_walls[p.wall];
            w.body = cut_from(
                std::mem::replace(&mut w.body, Body::Union { of: Vec::new() }),
                void,
            );
            let h = opo_recipe::derive::cut_height(&wall.ev) - lift;
            if let Some(c) = &chord {
                // The opening in the layer areas, if the void reaches the plan cut.
                if let Some((lo, hi)) = raw_void.as_ref().and_then(opo_recipe::chord::bounds)
                    && lo[2] <= h
                    && h <= hi[2]
                {
                    curved_openings[p.wall].push((*c, lo[0], hi[0]));
                }
            } else {
                // The opening in the layer areas too, from its footprint at the wall's cut height.
                let foot = opo_recipe::host::void_footprint(
                    &p.object.object.def,
                    &p.object.ev,
                    o,
                    d,
                    seat,
                    h,
                )
                .map_err(err)?;
                for (area, _) in &mut layer_areas[p.wall] {
                    *area = opo_recipe::joins::difference_exact(area, &foot);
                }
                if let Some((lo, hi)) = raw_void.as_ref().and_then(opo_recipe::chord::bounds) {
                    void_boxes[p.wall].push((foot.clone(), lo[2] + lift, hi[2] + lift));
                }
                opening = Some((p.wall, foot, o, d));
            }
        }
        let parts: Vec<Part> = p
            .object
            .model(lod)?
            .into_iter()
            .map(|mut part| {
                part.body = part.body.mapped(&place);
                part
            })
            .collect();
        // Where the object's frame parts lie across the wall (offsets from the path).
        let frame = {
            let n = [-d[1], d[0]];
            let across: Vec<f64> = parts
                .iter()
                .filter(|x| x.category == Some(PartCategory::Frame))
                .filter_map(|x| opo_recipe::chord::bounds(&x.body))
                .flat_map(|(lo, hi)| {
                    [
                        [lo[0], lo[1]],
                        [lo[0], hi[1]],
                        [hi[0], lo[1]],
                        [hi[0], hi[1]],
                    ]
                })
                .map(|q| (q[0] - o[0]) * n[0] + (q[1] - o[1]) * n[1])
                .collect();
            (!across.is_empty()).then(|| {
                [
                    across.iter().copied().fold(f64::INFINITY, f64::min),
                    across.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                ]
            })
        };
        if let Some((w, foot, o, d)) = opening {
            openings.push((w, foot, o, d, frame));
        }
        if chord.is_none()
            && let Some((lo, hi)) = placed_void.as_ref().and_then(opo_recipe::chord::bounds)
        {
            let along: Vec<f64> = [
                [lo[0], lo[1]],
                [lo[0], hi[1]],
                [hi[0], lo[1]],
                [hi[0], hi[1]],
            ]
            .iter()
            .map(|q| at + (q[0] - o[0]) * d[0] + (q[1] - o[1]) * d[1])
            .collect();
            // How far across the wall the void reaches (offsets from the path, to the left) and
            // its outline in the plane of the wall (an arched head is not a box).
            let n = [-d[1], d[0]];
            let across: Vec<f64> = [
                [lo[0], lo[1]],
                [lo[0], hi[1]],
                [hi[0], lo[1]],
                [hi[0], hi[1]],
            ]
            .iter()
            .map(|q| (q[0] - o[0]) * n[0] + (q[1] - o[1]) * n[1])
            .collect();
            let across = [
                across.iter().copied().fold(f64::INFINITY, f64::min),
                across.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            ];
            let through = across[0] <= wall_back + 1e-6 && across[1] >= wall_front - 1e-6;
            section_voids[p.wall].push((
                [
                    along.iter().copied().fold(f64::INFINITY, f64::min),
                    along.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                ],
                opo_recipe::wrap::SectionVoid {
                    z: [lo[2], hi[2]],
                    frame,
                    across: (!through).then_some(across),
                    outline: placed_void
                        .as_ref()
                        .map(|v| opo_recipe::wrap::void_outline(v, o, d, at))
                        .unwrap_or_default(),
                },
            ));
        }
        let symbols = p
            .object
            .plan_symbols(lod)?
            .into_iter()
            .map(|mut s| {
                // Plan symbols stay in the plan (z = 0), whatever the object's height.
                let flat = |q: [f64; 3]| {
                    let [x, y, _] = place(q);
                    [x, y, q[2]]
                };
                s.curves = s.curves.iter().map(|c| c.mapped(&flat)).collect();
                s.area = s.area.map(|a| a.mapped(&flat));
                s
            })
            .collect();
        let plan_cut = p
            .object
            .plan_cut(lod)?
            .into_iter()
            .map(|mut part| {
                part.body = part.body.mapped(&place);
                part
            })
            .collect();
        scene_objects.push(SceneObject {
            parts,
            symbols,
            plan_cut,
            void: placed_void,
        });
    }
    // Layers that wrap (proposal 0010): the returns, once every opening is cut.
    for (i, (w, areas)) in walls.iter().zip(layer_areas.iter_mut()).enumerate() {
        let wraps = opo_recipe::wrap::layer_wraps(&w.ev);
        if wraps.iter().all(|x| *x == opo_recipe::wrap::Wrap::None) {
            continue;
        }
        if plans[i].curve.is_some() {
            return Err(Error(
                "layers that wrap are not supported in a wall along an arc yet (proposal 0013, a later slice)".into(),
            ));
        }
        let plan = &plans[i];
        let layers: Vec<opo_recipe::wrap::WrapLayer> = plan
            .layers
            .iter()
            .zip(&wraps)
            .map(
                |((start, thickness, _, _), wrap)| opo_recipe::wrap::WrapLayer {
                    start: *start,
                    thickness: *thickness,
                    wrap: *wrap,
                },
            )
            .collect();
        let mut polys: Vec<opo_recipe::MultiPolygon<f64>> =
            areas.iter().map(|(a, _)| a.clone()).collect();
        for (wall, foot, o, d, frame) in &openings {
            if *wall == i {
                opo_recipe::wrap::wrap_at_opening(
                    &mut polys,
                    &layers,
                    plan.left,
                    plan.thickness,
                    foot,
                    *o,
                    *d,
                    *frame,
                );
            }
        }
        // Free ends: a path end that meets no wall.
        let path = &plan.path;
        if path.len() >= 2 {
            let last = path.len() - 1;
            for (start, point, dir) in [
                (
                    true,
                    path[0],
                    [path[1][0] - path[0][0], path[1][1] - path[0][1]],
                ),
                (
                    false,
                    path[last],
                    [
                        path[last][0] - path[last - 1][0],
                        path[last][1] - path[last - 1][1],
                    ],
                ),
            ] {
                let end = if start {
                    opo_recipe::joins::WallEnd::Start
                } else {
                    opo_recipe::joins::WallEnd::End
                };
                if joined[i].meetings.iter().any(|m| m.end == end) {
                    continue;
                }
                let len = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
                if len < 1e-12 {
                    continue;
                }
                opo_recipe::wrap::wrap_at_end(
                    &mut polys,
                    &layers,
                    plan.left,
                    plan.thickness,
                    point,
                    [dir[0] / len, dir[1] / len],
                    start,
                );
            }
        }
        for ((a, _), p) in areas.iter_mut().zip(polys) {
            *a = p;
        }
    }
    for (i, (w, areas)) in scene_walls.iter_mut().zip(layer_areas).enumerate() {
        if let Some(curve) = &plans[i].curve {
            let plan = &plans[i];
            if let Some(a) = arc_joins[i].take() {
                // Openings in a joined wall: its layers are polygons (arcs tessellated at 10 µm)
                // with the opening strips cut out.
                let reach = plan.thickness + 0.05;
                w.layers = a
                    .layers
                    .into_iter()
                    .zip(&a.joined.layers)
                    .zip(&plan.layers)
                    .map(|((p, (poly, _, _)), (_, _, material, _))| {
                        let profile = if curved_openings[i].is_empty() {
                            p
                        } else {
                            opo_recipe::chord::polygon_layer(poly, &curved_openings[i], reach)
                        };
                        (profile, material.clone())
                    })
                    .collect();
                continue;
            }
            w.layers = plan
                .layers
                .iter()
                .enumerate()
                .map(|(k, (start, thickness, material, _))| {
                    let (l, r) = (plan.left - start, plan.left - start - thickness);
                    let profile = if curved_openings[i].is_empty() {
                        exact_layer(walls[i], k)?
                    } else if curve.pieces.len() > 1 {
                        // A chain of lines and arcs (proposal 0026): the exact layer less the
                        // opening strips.
                        opo_recipe::chord::strip_layer(
                            exact_layer(walls[i], k)?,
                            &curved_openings[i],
                            plan.thickness + 0.05,
                        )
                    } else {
                        opo_recipe::chord::arc_layer(curve, l, r, &curved_openings[i])
                            .map_err(err)?
                    };
                    Ok((profile, material.clone()))
                })
                .collect::<Result<Vec<_>, Error>>()?;
            continue;
        }
        let plan = &plans[i];
        let wraps = opo_recipe::wrap::layer_wraps(&walls[i].ev);
        w.section = Some(WallSection {
            layers: plan
                .layers
                .iter()
                .enumerate()
                .map(|(k, (start, thickness, material, _))| {
                    (
                        opo_recipe::wrap::WrapLayer {
                            start: *start,
                            thickness: *thickness,
                            wrap: wraps.get(k).copied().unwrap_or_default(),
                        },
                        material.clone(),
                    )
                })
                .collect(),
            left: plan.left,
            thickness: plan.thickness,
            heights: [plan.bottom, plan.top],
            voids: std::mem::take(&mut section_voids[i]),
            top_line: top_lines[i]
                .as_ref()
                .map(|t| t.points.clone())
                .unwrap_or_default(),
            bottom_line: bottom_lines[i]
                .as_ref()
                .map(|t| t.points.clone())
                .unwrap_or_default(),
            face: faces[i]
                .as_ref()
                .map(|f| [f.height, f.slope_along, f.slope_across]),
            path: plan.path.clone(),
        });
        w.layers = areas
            .into_iter()
            .map(|(a, m)| {
                let area = if a.0.is_empty() {
                    Profile::Union { of: Vec::new() }
                } else {
                    Profile::polygons(&a)
                };
                (area, m)
            })
            .collect();
    }
    let elements = if others.is_empty() && drawn.is_none() {
        Vec::new()
    } else {
        cut_elements(
            walls,
            &plans,
            &joined,
            &mut scene_walls,
            &void_boxes,
            others,
            lod,
            whole,
            [&top_lines, &bottom_lines],
            &faces,
            drawn,
        )?
    };
    Ok(Scene {
        walls: scene_walls,
        objects: scene_objects,
        elements,
    })
}

/// The exact profile of a wall's recipe step that gives a region (a wall along an arc).
fn exact_profile(w: &Evaluated<'_>, step: &str) -> Result<Profile, Error> {
    w.ev.items(step)
        .map_err(err)?
        .into_iter()
        .find_map(|g| match g.exact {
            Some(opo_recipe::exact::Exact::Profile { profile, .. }) => Some(profile),
            _ => None,
        })
        .ok_or_else(|| Error(format!("the wall's {step} has no exact shape")))
}

/// Layer `index` of a wall along arcs with no opening: the exact band of the wall's own recipe
/// (`layer_bands`).
fn exact_layer(w: &Evaluated<'_>, index: usize) -> Result<Profile, Error> {
    let bands = w.ev.items("layer_bands").map_err(err)?;
    match bands.get(index).and_then(|g| g.exact.clone()) {
        Some(opo_recipe::exact::Exact::Profile { profile, .. }) => Ok(profile),
        _ => Err(Error(
            "the wall's layer_bands have no exact shape for each layer".into(),
        )),
    }
}

/// Cut the walls and the other elements against each other (proposal 0011): fill each wall's
/// cut layers, take what a wall lost from its solid, and return the other elements.
#[allow(clippy::too_many_arguments)]
fn cut_elements(
    walls: &[&Evaluated<'_>],
    plans: &[opo_recipe::joins::WallPlan],
    joined: &[opo_recipe::joins::JoinedWall],
    scene_walls: &mut [SceneWall],
    void_boxes: &[Vec<elements::Void>],
    others: &[&Evaluated<'_>],
    lod: Lod,
    whole: &[(usize, usize)],
    [top_lines, bottom_lines]: [&[Option<opo_recipe::top_line::TopLine>]; 2],
    faces: &[Option<opo_recipe::top_line::Face>],
    mut drawn: Option<&mut Vec<DrawnLayer>>,
) -> Result<Vec<SceneElement>, Error> {
    let heights = |w: &Evaluated<'_>| -> Result<(f64, f64), Error> {
        let n = |k: &str| {
            w.value(k)?
                .as_f64()
                .ok_or_else(|| Error(format!("the wall's {k} is not a number")))
        };
        Ok((n("bottom")?, n("top")?))
    };
    let mut all = Vec::new();
    let mut spans = Vec::new();
    for (w, (plan, j)) in walls.iter().zip(plans.iter().zip(joined)) {
        let (bottom, top) = heights(w)?;
        spans.push((bottom, top));
        let i = all.len();
        all.push(if plan.curve.is_some() {
            cuts::Element::new(cuts::Kind::Other, Vec::new())
        } else if top_lines[i].is_some() || bottom_lines[i].is_some() || faces[i].is_some() {
            // A wall under a top line or a top face, or over a bottom line, is cut by its true
            // shape (proposals 0019, 0024).
            cuts::Element::from_shaped_wall(
                j,
                &cuts::WallShape {
                    path: &plan.path,
                    left: plan.left,
                    thickness: plan.thickness,
                    bottom: plan.bottom,
                    top,
                    top_line: top_lines[i].as_ref(),
                    bottom_line: bottom_lines[i].as_ref(),
                    face: faces[i].as_ref(),
                },
            )
        } else {
            cuts::Element::from_wall(j, bottom, top)
        });
    }
    let reads = others
        .iter()
        .map(|e| elements::read(e, lod))
        .collect::<Result<Vec<_>, _>>()?;
    all.extend(reads.iter().map(|r| r.element.clone()));
    let result = cuts::cut(&all, whole);
    // The exact solid of each layer of a wall under a top line or a top face, or over a bottom
    // line, before the cuts.
    let mut shaped: Vec<Option<Vec<Option<Body>>>> = Vec::new();
    for (i, (plan, j)) in plans.iter().zip(joined).enumerate() {
        let lined = top_lines[i].is_some() || bottom_lines[i].is_some() || faces[i].is_some();
        shaped.push(if plan.curve.is_none() && lined {
            Some(
                j.layers
                    .iter()
                    .map(|(region, _, _)| {
                        shaped_layer_body(
                            plan,
                            top_lines[i].as_ref(),
                            bottom_lines[i].as_ref(),
                            faces[i].as_ref(),
                            region,
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            )
        } else {
            None
        });
    }
    // The original solid of a layer, by (element, layer), for the layers that cut it.
    let body_of = |(e, l): (usize, usize)| -> Option<Body> {
        if e < walls.len() {
            if let Some(bodies) = &shaped[e] {
                return bodies.get(l).cloned().flatten();
            }
            let layer = all[e].layers.get(l)?;
            elements::extruded(&layer.region, layer.bottom, layer.top)
        } else {
            reads[e - walls.len()].original.get(l).cloned()
        }
    };
    for (i, sw) in scene_walls.iter_mut().enumerate() {
        if plans[i].curve.is_some() {
            // Left whole by the cuts; a drawing takes its layers as joined in plan.
            if let Some(d) = drawn.as_deref_mut() {
                let (bottom, top) = spans[i];
                let structure = |f: &Option<String>| f.as_deref() == Some("structure");
                let all_core = !joined[i].layers.iter().any(|(_, _, f)| structure(f));
                for (k, (region, material, function)) in joined[i].layers.iter().enumerate() {
                    let pieces =
                        elements::with_voids(&[(bottom, top, region.clone())], &void_boxes[i]);
                    d.push(DrawnLayer {
                        element: i,
                        layer: k,
                        cut: as_cut(pieces, Vec::new()),
                        material: material.clone(),
                        core: all_core || structure(function),
                        whole: None,
                    });
                }
            }
            continue;
        }
        let mut minus = Vec::new();
        for (k, ((layer, c), (region, material, _))) in all[i]
            .layers
            .iter()
            .zip(&result[i])
            .zip(&joined[i].layers)
            .enumerate()
        {
            let _ = region;
            if let Some(solids) = &c.solids {
                // Beaten by a sloped or leaning layer: the layer's solids, less the openings.
                use opo_recipe::convex::Convex;
                let left: Vec<Convex> = without_voids(solids.clone(), &void_boxes[i]);
                let from = match shaped[i].as_ref().and_then(|b| b.get(k).cloned().flatten()) {
                    // The layer's exact solid less the openings, each as the part of its box
                    // over the layer.
                    Some(b) => {
                        let voids: Vec<Body> = void_boxes[i]
                            .iter()
                            .filter_map(|(foot, a, z)| {
                                elements::extruded(&meet(&layer.region, foot), *a, *z)
                            })
                            .collect();
                        if voids.is_empty() {
                            b
                        } else {
                            Body::Difference {
                                from: Box::new(b),
                                minus: voids,
                            }
                        }
                    }
                    None => elements::solid(&elements::with_voids(
                        &elements::whole(layer),
                        &void_boxes[i],
                    )),
                };
                // What a flat layer took from this one is taken from the wall's solid too: the
                // cutting layer's prism over this layer's plan region and heights.
                for &(e, l) in &c.beaten_by {
                    let Some(by) = all.get(e).and_then(|x| x.layers.get(l)) else {
                        continue;
                    };
                    if by.solid.is_some() {
                        continue;
                    }
                    let (lo, hi) = (by.bottom.max(layer.bottom), by.top.min(layer.top));
                    if hi > lo {
                        minus.extend(elements::extruded(&meet(&layer.region, &by.region), lo, hi));
                    }
                }
                let mut cut_layer = c.clone();
                cut_layer.volume = left.iter().map(Convex::volume).sum();
                cut_layer.solids = Some(left);
                sw.cut.push(CutPart {
                    material: material.clone(),
                    body: elements::difference(&from, &c.beaten_by, &body_of),
                    volume: cut_layer.volume,
                    footprint: elements::footprint_of(&cut_layer),
                });
                if let Some(d) = drawn.as_deref_mut() {
                    let original = layer.solid.clone().unwrap_or_else(|| {
                        cuts::region_solids(&layer.region, layer.bottom, layer.top)
                    });
                    let whole = without_voids(original, &void_boxes[i]);
                    d.push(DrawnLayer {
                        element: i,
                        layer: k,
                        cut: cut_layer,
                        material: material.clone(),
                        core: layer.core,
                        whole: Some(cuts::CutLayer {
                            pieces: Vec::new(),
                            volume: whole.iter().map(Convex::volume).sum(),
                            solids: Some(whole),
                            beaten_by: Vec::new(),
                        }),
                    });
                }
                continue;
            }
            let was = elements::with_voids(&elements::whole(layer), &void_boxes[i]);
            let now = elements::with_voids(&c.pieces, &void_boxes[i]);
            minus.extend(elements::minus(&was, &now));
            sw.cut.push(CutPart {
                material: material.clone(),
                body: elements::solid(&now),
                volume: elements::volume(&now),
                footprint: elements::footprint(&now),
            });
            if let Some(d) = drawn.as_deref_mut() {
                d.push(DrawnLayer {
                    element: i,
                    layer: k,
                    cut: as_cut(now, c.beaten_by.clone()),
                    material: material.clone(),
                    core: layer.core,
                    whole: Some(as_cut(was, Vec::new())),
                });
            }
        }
        if !minus.is_empty() {
            sw.body = match std::mem::replace(&mut sw.body, Body::Union { of: Vec::new() }) {
                Body::Difference { from, minus: mut m } => {
                    m.extend(minus);
                    Body::Difference { from, minus: m }
                }
                b => Body::Difference {
                    from: Box::new(b),
                    minus,
                },
            };
        }
    }
    if let Some(d) = drawn {
        for (k, r) in reads.iter().enumerate() {
            let e = walls.len() + k;
            for (l, (cut, material)) in result[e].iter().zip(&r.materials).enumerate() {
                d.push(DrawnLayer {
                    element: e,
                    layer: l,
                    cut: cut.clone(),
                    material: material.clone(),
                    core: all
                        .get(e)
                        .and_then(|x| x.layers.get(l))
                        .is_none_or(|x| x.core),
                    whole: None,
                });
            }
        }
    }
    Ok(reads
        .iter()
        .enumerate()
        .map(|(k, r)| elements::result(r, &result[walls.len() + k], &body_of))
        .collect())
}
