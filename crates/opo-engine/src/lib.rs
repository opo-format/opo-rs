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
mod areas;
mod host_top;
mod roof_frame;
pub mod slab_cut;
pub use roof_frame::{RoofFace, RoofFrame, roof_frame};
pub use slab_cut::{ElementCut, SlabCuts, resolve_slab_cuts};
mod elements;
mod shaped;
pub use elements::{CutPart, SceneElement, merge_by_layer, merge_by_material};
pub use opo_feel::curve_fit::{Fit, fit_arcs, fit_nurbs};
pub use opo_recipe::FlatSolids;
pub use opo_recipe::Renamed;
pub use opo_recipe::aliases::ReadValues;
use opo_recipe::exact::Exact;
pub use opo_recipe::exact::{
    Body, LoftFace, Loop, NurbsCurve, PolyFace, Profile, area_vector, loft_faces,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

/// A connection point of an object, evaluated for its values (spec §4.9a, proposal 0066).
/// `shape`, `diameter`, `width`, `height` and `up` are `None` where the port does not give them
/// (`up` is a unit vector at a right angle to `direction`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct EvaluatedPort {
    /// The port's name.
    pub name: String,
    /// CABLE, CABLECARRIER, DUCT, PIPE, WIRELESS, USERDEFINED or NOTDEFINED.
    pub port_type: String,
    /// The trade size, as the object states it.
    pub nominal_size: Option<f64>,
    /// Where the port is, in the object's frame.
    pub position: [f64; 3],
    /// Which way the port faces (unit vector), out of the object.
    pub direction: [f64; 3],
    /// `"round"`, `"rectangular"` or `"tray"`.
    pub shape: Option<String>,
    /// Outside diameter of a round end.
    pub diameter: Option<f64>,
    /// Outside width of a rectangular end or a tray.
    pub width: Option<f64>,
    /// Outside height of a rectangular end or a tray, along `up`.
    pub height: Option<f64>,
    /// The direction the height is measured along.
    pub up: Option<[f64; 3]>,
}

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
#[non_exhaustive]
pub struct Context {
    /// Elevation of the storey (`level.elevation`), in metres.
    pub level_elevation: f64,
    /// Height of the storey, floor to floor (`level.height`): a wall whose top follows the
    /// storey reaches it.
    pub level_height: f64,
    /// Height of the plan cut above the storey (`view.cut_height`).
    pub cut_height: f64,
    /// The evaluation option `flat_solids` (proposal 0060): with [`FlatSolids::Closed`] a
    /// difference or union of solids with flat faces only comes back as closed polyhedra
    /// ([`Body::FlatSolid`]), one for each connected piece, from [`Evaluated::model`]. The
    /// default, [`FlatSolids::AsGiven`], changes nothing.
    pub flat_solids: FlatSolids,
}

impl Default for Context {
    /// A 3 m storey at elevation 0, cut at 1.2 m (the conformance suite's default context).
    fn default() -> Context {
        Context {
            level_elevation: 0.0,
            level_height: 3.0,
            cut_height: 1.2,
            flat_solids: FlatSolids::AsGiven,
        }
    }
}

impl Context {
    /// The default context: a 3 m storey at elevation 0, cut at 1.2 m (same as
    /// [`Context::default`]).
    pub fn new() -> Context {
        Context::default()
    }

    /// The same context with the evaluation option `flat_solids` (proposal 0060).
    pub fn with_flat_solids(mut self, flat_solids: FlatSolids) -> Context {
        self.flat_solids = flat_solids;
        self
    }

    /// The same context at another elevation of the storey, in metres.
    pub fn with_level_elevation(mut self, metres: f64) -> Context {
        self.level_elevation = metres;
        self
    }

    /// The same context with another storey height, in metres.
    pub fn with_level_height(mut self, metres: f64) -> Context {
        self.level_height = metres;
        self
    }

    /// The same context with another height of the plan cut above the storey, in metres.
    pub fn with_cut_height(mut self, metres: f64) -> Context {
        self.cut_height = metres;
        self
    }
}

/// An object type: its parameters, slots and recipe.
#[derive(Debug, Clone)]
pub struct Object {
    def: TypeDefinition,
}

/// A parameter, for the application's settings panel.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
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
#[non_exhaustive]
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

    /// The values and inputs that this object does not declare, as warnings: each names the
    /// object, the wrong name and the closest declared one (a misspelt value is ignored by
    /// an evaluation, which carries the same warnings).
    pub fn unknown_names(
        &self,
        values: &Map<String, Json>,
        inputs: &Map<String, Json>,
    ) -> Vec<String> {
        opo_recipe::unknown_names(&self.def, values, inputs)
    }

    /// `values` read by the current names of this object's settings (proposal 0074): a value
    /// under a former name (`aliases`) becomes the value of its setting, a choice value that is
    /// a former option (`option_aliases`) becomes the current option, and a value under a
    /// retired name is dropped. Returns the values, the pairs that were translated (see
    /// [`Object::evaluate`], whose result lists the same) and the `alias_ignored` and
    /// retired-name warnings. An application calls this to rewrite its saved values without
    /// evaluating.
    pub fn read_values(&self, values: &Map<String, Json>) -> ReadValues {
        opo_recipe::aliases::read_values(&self.def, values)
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
        let input = opo_recipe::Input::new()
            .with_values(values.clone())
            .with_inputs(inputs.clone())
            .with_context(ctx)
            .with_flat_solids(context.flat_solids);
        let ev = opo_recipe::run(&self.def, &input, &library.resolver).map_err(err)?;
        Ok(Evaluated { object: self, ev })
    }
}

/// A roof that cuts another, named for [`Object::evaluate_cut_by`] (proposal 0062).
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Cutter<'a, 'b> {
    /// The evaluated cutting roof, or `None` when the name led to no element.
    pub roof: Option<&'b Evaluated<'a>>,
    /// How far this roof's own z is above the z of the roof it cuts, in metres (the storeys
    /// differ): 0 when both are on the same storey.
    pub dz: f64,
}

impl<'a, 'b> Cutter<'a, 'b> {
    /// A cutting roof on the same storey.
    pub fn new(roof: &'b Evaluated<'a>) -> Cutter<'a, 'b> {
        Cutter {
            roof: Some(roof),
            dz: 0.0,
        }
    }
}

/// The slopes of `top` (a list of flat lists x1, y1, z1, x2, …) raised by `dz`, or why it is
/// not a top surface.
fn shifted_top_surface(top: &Json, dz: f64) -> Result<Vec<Json>, String> {
    let slopes = top
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("it has no top surface (its value `top_surface` is empty or missing)")?;
    slopes
        .iter()
        .map(|slope| {
            let flat = slope
                .as_array()
                .filter(|f| !f.is_empty() && f.len() % 3 == 0)
                .ok_or("its top surface is not a list of x, y, z numbers")?;
            flat.iter()
                .enumerate()
                .map(|(i, n)| {
                    n.as_f64()
                        .map(|x| Json::from(if i % 3 == 2 { x + dz } else { x }))
                        .ok_or("its top surface has a value that is not a number")
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Json::Array)
                .map_err(str::to_owned)
        })
        .collect()
}

impl Object {
    /// [`Object::evaluate_in`] for a roof that other roofs cut (proposal 0062). Each cutter's
    /// derived value `top_surface` is given to this object's input `cut_by`, so the roof ends
    /// under them. A cutter that is missing or has no top surface (a wall, a roof the engine
    /// cannot use) is **left out with a warning** that names its place, and the roof is
    /// evaluated without it (all of them left out: uncut). A `cut_by` given in `inputs` is
    /// ignored, with a warning, when at least one cutter is used: the names win.
    pub fn evaluate_cut_by(
        &self,
        library: &Library,
        values: &Map<String, Json>,
        inputs: &Map<String, Json>,
        host: Option<&Map<String, Json>>,
        context: &Context,
        cutters: &[Cutter<'_, '_>],
    ) -> Result<Evaluated<'_>, Error> {
        let mut warnings = Vec::new();
        let mut surfaces: Vec<Json> = Vec::new();
        for (k, c) in cutters.iter().enumerate() {
            let place = k + 1;
            let Some(roof) = c.roof else {
                warnings.push(format!(
                    "cut_by: the element {place} of the list does not exist; this roof is not cut by it"
                ));
                continue;
            };
            let top = roof.value("top_surface").map_err(|e| e.to_string());
            match top.and_then(|t| shifted_top_surface(&t, c.dz)) {
                Ok(s) => surfaces.extend(s),
                Err(why) => warnings.push(format!(
                    "cut_by: element {place} of the list cannot cut this roof: {why}; this roof is not cut by it"
                )),
            }
        }
        let mut inputs = inputs.clone();
        if !surfaces.is_empty() {
            if inputs
                .get("cut_by")
                .and_then(Json::as_array)
                .is_some_and(|a| !a.is_empty())
            {
                warnings.push(
                    "cut_by: the numbers given in `cut_by` are ignored, because roofs are named as cutters; the names win"
                        .to_owned(),
                );
            }
            inputs.insert("cut_by".into(), Json::Array(surfaces));
        }
        let mut ev = self.evaluate_in(library, values, &inputs, host, context)?;
        ev.ev.warnings.extend(warnings);
        Ok(ev)
    }
}

/// One element of a list some of whose elements cut others, for [`evaluate_cut_items`]
/// (proposal 0062).
pub struct CutItem<'o> {
    /// The object of the element.
    pub object: &'o Object,
    /// Its values.
    pub values: Map<String, Json>,
    /// Its inputs.
    pub inputs: Map<String, Json>,
    /// The places (from 0, in the list) of the elements that cut it.
    pub cut_by: Vec<usize>,
    /// Its storey and plan cut.
    pub context: Context,
    /// Its z above the base of the first storey, to bring cutters on other storeys to its own z.
    pub z: f64,
}

/// Evaluate a list of elements some of which cut others: the cutters are evaluated first,
/// whatever the order of the list; the result is in the order of the list. Elements that cut
/// each other, directly or through others, are an error that names them; a place outside the
/// list is a warning on the element.
pub fn evaluate_cut_items<'o>(
    library: &Library,
    items: &[CutItem<'o>],
) -> Result<Vec<Evaluated<'o>>, Error> {
    let n = items.len();
    let mut state = vec![0u8; n]; // 0 new, 1 in progress, 2 done
    let mut order = Vec::with_capacity(n);
    fn visit(
        i: usize,
        items: &[CutItem<'_>],
        state: &mut [u8],
        order: &mut Vec<usize>,
        path: &mut Vec<usize>,
    ) -> Result<(), String> {
        match state[i] {
            2 => return Ok(()),
            1 => {
                let at = path.iter().position(|p| *p == i).unwrap_or(0);
                let names: Vec<String> = path[at..].iter().map(|p| (p + 1).to_string()).collect();
                return Err(format!(
                    "cut_by: the elements {} cut each other (a roof cannot be cut by a roof that it cuts)",
                    names.join(", ")
                ));
            }
            _ => {}
        }
        state[i] = 1;
        path.push(i);
        for &c in &items[i].cut_by {
            if c < items.len() {
                visit(c, items, state, order, path)?;
            }
        }
        path.pop();
        state[i] = 2;
        order.push(i);
        Ok(())
    }
    for i in 0..n {
        visit(i, items, &mut state, &mut order, &mut Vec::new()).map_err(Error)?;
    }
    let mut done: Vec<Option<Evaluated<'o>>> = (0..n).map(|_| None).collect();
    for i in order {
        let it = &items[i];
        let cutters: Vec<Cutter<'_, '_>> = it
            .cut_by
            .iter()
            .map(|&c| Cutter {
                roof: done.get(c).and_then(Option::as_ref),
                dz: items.get(c).map_or(0.0, |o| o.z - it.z),
            })
            .collect();
        let ev = if cutters.is_empty() {
            it.object
                .evaluate_in(library, &it.values, &it.inputs, None, &it.context)?
        } else {
            it.object.evaluate_cut_by(
                library,
                &it.values,
                &it.inputs,
                None,
                &it.context,
                &cutters,
            )?
        };
        done[i] = Some(ev);
    }
    Ok(done.into_iter().map(|e| e.expect("evaluated")).collect())
}

/// One solid of an object's model, or one face (proposal 0033).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Part {
    /// The exact solid, or the exact face.
    pub body: Body,
    /// Material key in the object's materials.
    pub material: Option<String>,
    /// Part name (`Frame`, `Leaf`…).
    pub part: Option<String>,
    /// Part category, for levels of detail (proposal 0005).
    pub category: Option<PartCategory>,
}

impl Part {
    /// A part with the solid or face `body`, and no material, name or category.
    pub fn new(body: Body) -> Self {
        Part {
            body,
            material: None,
            part: None,
            category: None,
        }
    }

    /// Set the material key.
    #[must_use]
    pub fn with_material(mut self, material: impl Into<String>) -> Self {
        self.material = Some(material.into());
        self
    }

    /// Set the part name.
    #[must_use]
    pub fn with_part(mut self, part: impl Into<String>) -> Self {
        self.part = Some(part.into());
        self
    }

    /// Set the part category.
    #[must_use]
    pub fn with_category(mut self, category: PartCategory) -> Self {
        self.category = Some(category);
        self
    }

    /// What the part is (proposal 0033): `"face"` for a flat surface with no thickness,
    /// `"solid"` for everything else.
    pub fn kind(&self) -> &'static str {
        if self.body.is_face() { "face" } else { "solid" }
    }

    /// The area of a face, in m², exactly (arcs stay arcs); `None` for a solid.
    pub fn area(&self) -> Option<f64> {
        self.body.face_area()
    }

    /// The unit normal of a face by the right-hand rule on its outline; `None` for a solid
    /// and for a union of faces.
    pub fn normal(&self) -> Option<[f64; 3]> {
        self.body.face_normal()
    }

    /// The volume of the part in m³: 0 for a face, which no volume or weight counts.
    pub fn volume(&self) -> f64 {
        self.body.volume()
    }
}

/// Where a hosted object stands and how it flips (opo#50): its insertion point, directions and
/// the planes it is mirrored across, all in one coordinate system (the object's own, or the
/// world's after [`Frame::placed`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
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
#[non_exhaustive]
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

/// Which floor an object's slab opening is for (proposal 0068), as [`Evaluated::slab_opening`]
/// takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Level {
    /// The floor the object arrives at: the slab above it.
    Upper,
    /// The floor it leaves from, for what reaches below it (a pit).
    Lower,
}

/// What the user decided about the cut an object makes in a slab (proposal 0068).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CutMode {
    /// The object's own outline, following the object.
    Auto,
    /// The outline the user edited, exactly as stored.
    Edited,
    /// No cut; a stored outline is kept.
    None,
}

/// The `slab_cut` setting of one level of a placed object (schema `slab-cut.json`): the mode
/// and, for an edited cut, the stored outline and the automatic outline it was edited from,
/// both in the object's own plan coordinates.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SlabCut {
    /// The decision.
    pub mode: CutMode,
    /// The stored outline (kept also when the mode is `None`).
    pub outline: Vec<Profile>,
    /// The automatic outline at the moment of the edit.
    pub auto_outline: Vec<Profile>,
}

impl SlabCut {
    /// The automatic cut.
    pub fn auto() -> SlabCut {
        SlabCut {
            mode: CutMode::Auto,
            outline: Vec::new(),
            auto_outline: Vec::new(),
        }
    }

    /// Reads one level's setting (`{"mode": …, "outline": …, "auto_outline": …}`, schema
    /// `slab-cut.json`). Vertices are `[x, y]` or `[x, y, bulge]` (bulge = tan(sweep / 4) of
    /// the arc to the next vertex), so arcs stay exact arcs. An error names what is wrong.
    pub fn from_json(v: &Json) -> Result<SlabCut, Error> {
        let mode = match v.get("mode").and_then(Json::as_str) {
            Some("auto") => CutMode::Auto,
            Some("edited") => CutMode::Edited,
            Some("none") => CutMode::None,
            other => {
                return Err(Error(format!(
                    "slab_cut: mode must be auto, edited or none, not {other:?}"
                )));
            }
        };
        let region = |key: &str| -> Result<Vec<Profile>, Error> {
            let Some(r) = v.get(key) else {
                return Ok(Vec::new());
            };
            let loops = r
                .as_array()
                .ok_or_else(|| Error(format!("slab_cut: {key} must be a list of outlines")))?;
            loops.iter().map(|l| outline_profile(key, l)).collect()
        };
        let cut = SlabCut {
            mode,
            outline: region("outline")?,
            auto_outline: region("auto_outline")?,
        };
        if mode == CutMode::Edited && (cut.outline.is_empty() || cut.auto_outline.is_empty()) {
            return Err(Error(
                "slab_cut: mode edited needs `outline` and `auto_outline`".to_owned(),
            ));
        }
        if mode == CutMode::Auto && !(cut.outline.is_empty() && cut.auto_outline.is_empty()) {
            return Err(Error(
                "slab_cut: mode auto must not keep an outline (going back to auto drops it)"
                    .to_owned(),
            ));
        }
        Ok(cut)
    }
}

/// One closed outline of `[x, y]` or `[x, y, bulge]` vertices as an exact profile (counter-
/// clockwise; a clockwise one is turned round).
fn outline_profile(key: &str, v: &Json) -> Result<Profile, Error> {
    let bad = || {
        Error(format!(
            "slab_cut: {key}: an outline needs 3 or more [x, y] vertices"
        ))
    };
    let vs: Vec<[f64; 3]> = v
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .map(|p| {
            let a = p.as_array().ok_or_else(bad)?;
            let n = |i: usize| a.get(i).and_then(Json::as_f64);
            match (a.len(), n(0), n(1)) {
                (2 | 3, Some(x), Some(y)) => Ok([x, y, n(2).unwrap_or(0.0)]),
                _ => Err(bad()),
            }
        })
        .collect::<Result<_, _>>()?;
    if vs.len() < 3 {
        return Err(bad());
    }
    let mut curves = Vec::new();
    for i in 0..vs.len() {
        let (p, q) = (vs[i], vs[(i + 1) % vs.len()]);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let d = dx.hypot(dy);
        if d < 1e-12 {
            continue;
        }
        let b = p[2];
        if b.abs() < 1e-12 {
            curves.push(NurbsCurve::line([p[0], p[1], 0.0], [q[0], q[1], 0.0]));
        } else {
            let sweep = 4.0 * b.atan();
            let r = d / (2.0 * (sweep.abs() / 2.0).sin());
            // The centre lies left of the chord for a counter-clockwise arc under a half turn.
            let off = (d / 2.0) / (sweep / 2.0).tan();
            let c = [
                (p[0] + q[0]) / 2.0 - dy / d * off,
                (p[1] + q[1]) / 2.0 + dx / d * off,
            ];
            let start = (p[1] - c[1]).atan2(p[0] - c[0]);
            curves.push(NurbsCurve::arc(c, r, start, sweep, 0.0));
        }
    }
    let l = Loop(curves);
    let outer = if l.vector_area()[2] < 0.0 {
        l.reversed()
    } else {
        l
    };
    Ok(Profile::Area {
        outer,
        holes: Vec::new(),
    })
}

/// The cut to make in a slab for one object and floor, [`Evaluated::resolve_slab_opening`].
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct SlabOpening {
    /// The outlines to cut, in the object's own plan coordinates (empty: leave the slab whole).
    pub outlines: Vec<Profile>,
    /// What the user should look at; never blocks.
    pub warnings: Vec<String>,
}

/// What the plan of the floor an object arrives at draws (proposal 0057), from
/// [`Evaluated::plan_above`]: the same four things as the plan of its own floor.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct PlanAbove {
    /// The solids to cut or project (as [`Evaluated::plan_cut`]).
    pub cut: Vec<Part>,
    /// The height this plan is cut at, where it sets one (as [`Evaluated::plan_cut_height`]).
    pub cut_height: Option<f64>,
    /// Its symbols and areas (as [`Evaluated::plan_symbols`]).
    pub symbols: Vec<DrawingItem>,
    /// Its texts (as [`Evaluated::plan_texts`]).
    pub texts: Vec<PlanText>,
}

/// A text an object draws in its plan (an arrow label such as `UP`), from
/// [`Evaluated::plan_texts`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct PlanText {
    /// The string to draw.
    pub value: String,
    /// Where the text is centred, in plan coordinates of the object (z = 0).
    pub at: [f64; 3],
    /// The angle of the text's baseline in plan, in degrees, counter-clockwise from the
    /// object's +x. The `text` operation has no angle yet, so this is 0: the text is read
    /// along the object's x. An application that turns the object turns this angle with it, and
    /// does not mirror the text when the object is flipped (the point moves, the letters
    /// don't).
    pub angle: f64,
    /// The height of the letters on paper, in millimetres of the printed sheet, so the text
    /// stays readable whatever the scale of the plan (the `height` of the `text` operation is
    /// in printed metres).
    pub height_mm: f64,
    /// Line class (`annotation`, `symbol`…) of the item, as for [`DrawingItem::class`].
    pub class: Option<String>,
    /// Role of the item, as for [`DrawingItem::role`].
    pub role: Option<String>,
    /// Part category of the item, as for [`DrawingItem::category`].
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
    match b {
        Body::Union { of } => of.is_empty(),
        // An extrusion of a loop that encloses no area (a part of zero width) is no solid.
        Body::Extrusion { outer, .. } => {
            let a = outer.vector_area();
            a.iter().map(|x| x * x).sum::<f64>().sqrt() < 1e-12
        }
        _ => false,
    }
}

impl Evaluated<'_> {
    /// The object.
    pub fn object(&self) -> &Object {
        self.object
    }

    /// The value of the object's `solid_list` slot (proposal 0047), if it has one.
    fn solid_list(&self) -> Option<Json> {
        let slot = self
            .object
            .def
            .slots
            .iter()
            .flatten()
            .find(|s| s.kind == opo_model::SlotType::SolidList)?;
        self.ev.eval(&slot.name).ok().map(|v| v.to_json())
    }

    /// Problems the evaluation reports without stopping, in words for the user: a nested object
    /// given a value or input it does not declare, and every entry of the object's list of added
    /// and subtracted solids (proposal 0047) that could not be used, with its position in the
    /// list and why. Such an entry is left out, so the object is as it was before it.
    pub fn warnings(&self) -> &[String] {
        &self.ev.warnings
    }

    /// The names and options that were read through an alias (proposal 0074): `{alias, name}`
    /// for a setting and `{option_alias, option, name}` for a choice, in the order they were
    /// met and without repeats, for the evaluated object and every object nested in it (a
    /// pair from a nested object also names its `object`). The values were read as the
    /// current names; an application may rewrite its saved values with them at the next save
    /// (proposal 0074 item 7: only when the saved file refers to an object version that
    /// declares the new names). Empty for an object with no aliases.
    pub fn renamed(&self) -> &[opo_recipe::Renamed] {
        &self.ev.renamed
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

    /// Evaluate a FEEL expression in the object's environment (a derived value, a parameter, or
    /// the result of a recipe step by its id, such as `g.cells` for a `grid` step `g`).
    pub fn value(&self, expr: &str) -> Result<Json, Error> {
        Ok(self.ev.eval(expr).map_err(err)?.to_json())
    }

    /// The connection points of the object that exist for these values (spec §4.9a, proposal
    /// 0066), evaluated, with the problems found in them in words for the user. A port that
    /// gives a size with a mistake (a `width` without a `height`, a `diameter` beside a `width`,
    /// a shape that does not fit the sizes, an `up` along the direction) is still returned,
    /// with the fields it could use, and the problem is reported.
    pub fn ports(&self) -> (Vec<EvaluatedPort>, Vec<String>) {
        let (mut out, mut problems) = (Vec::new(), Vec::new());
        let num = |e: &Option<String>| -> Option<f64> {
            let v = self.ev.eval(e.as_ref()?).ok()?.to_json();
            v.as_f64()
        };
        let vec3 = |e: &str| -> Option<[f64; 3]> {
            let v = self.ev.eval(e).ok()?.to_json();
            let a = v.as_array()?;
            Some([
                a.first()?.as_f64()?,
                a.get(1)?.as_f64()?,
                a.get(2)?.as_f64()?,
            ])
        };
        for p in self.object.def.ports.iter().flatten() {
            if let Some(w) = &p.when {
                if !matches!(self.ev.eval(w), Ok(opo_feel::Value::Bool(true))) {
                    continue;
                }
            }
            let name = p.name.clone();
            let mut bad = |m: String| problems.push(format!("port {name}: {m}"));
            let (Some(position), Some(direction)) = (vec3(&p.position), vec3(&p.direction)) else {
                bad("its position or direction cannot be evaluated".into());
                continue;
            };
            let norm = |v: [f64; 3]| {
                let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                [v[0] / n, v[1] / n, v[2] / n]
            };
            let dir = norm(direction);
            let nominal_size = self
                .ev
                .eval(&p.nominal_size)
                .ok()
                .and_then(|v| v.to_json().as_f64());
            let (diameter, width, height) = (num(&p.diameter), num(&p.width), num(&p.height));
            let mut shape = match &p.shape {
                Some(e) => match self.ev.eval(e).ok().map(|v| v.to_json()) {
                    Some(Json::String(s))
                        if ["round", "rectangular", "tray"].contains(&s.as_str()) =>
                    {
                        Some(s)
                    }
                    _ => {
                        bad("shape must be \"round\", \"rectangular\" or \"tray\"".into());
                        None
                    }
                },
                None => None,
            };
            if width.is_some() != height.is_some() {
                bad("give both width and height, or neither".into());
            }
            if diameter.is_some() && (width.is_some() || height.is_some()) {
                bad("a round end has a diameter, not a width and a height".into());
            }
            for (k, v) in [("diameter", diameter), ("width", width), ("height", height)] {
                if v.is_some_and(|v| v.is_nan() || v <= 0.0) {
                    bad(format!("{k} must be above 0"));
                }
            }
            if shape.is_none() {
                shape = if diameter.is_some() {
                    Some("round".into())
                } else if width.is_some() && height.is_some() {
                    Some("rectangular".into())
                } else {
                    None
                };
            }
            match shape.as_deref() {
                Some("round") if diameter.is_none() => bad("a round end needs a diameter".into()),
                Some("rectangular" | "tray") if width.is_none() || height.is_none() => {
                    bad("a rectangular end or a tray needs a width and a height".into())
                }
                _ => {}
            }
            // `up`: given (made square to the direction) or the default of proposal 0066.
            let square = |u: [f64; 3]| {
                let d = u[0] * dir[0] + u[1] * dir[1] + u[2] * dir[2];
                let r = [u[0] - d * dir[0], u[1] - d * dir[1], u[2] - d * dir[2]];
                let n = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
                (n > 1e-9).then(|| [r[0] / n, r[1] / n, r[2] / n])
            };
            let mut up = None;
            if shape.as_deref().is_some_and(|s| s != "round") || p.up.is_some() {
                up = match &p.up {
                    Some(e) => match vec3(e).and_then(square) {
                        Some(u) => Some(u),
                        None => {
                            bad("up cannot be evaluated or lies along the direction".into());
                            None
                        }
                    },
                    None => square([0.0, 0.0, 1.0]).or_else(|| square([1.0, 0.0, 0.0])),
                };
            }
            out.push(EvaluatedPort {
                name: p.name.clone(),
                port_type: p.port_type.clone(),
                nominal_size,
                position,
                direction: dir,
                shape,
                diameter,
                width,
                height,
                up,
            });
        }
        (out, problems)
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
        self.parts(&id, rep.items.iter().flatten(), false)
    }

    /// The layer solids of the model at `lod`: the items with `role: layer_solid` (decision 0031).
    /// They are for hatching, cuts between elements and quantities, never part of the object's
    /// 3D shape, so [`Evaluated::model`] leaves them out. Empty when the model has none.
    pub fn layer_parts(&self, lod: Lod) -> Result<Vec<Part>, Error> {
        let id = format!("model.{}", lod_suffix(lod));
        let Some(rep) = self.object.def.representation(&id) else {
            return Ok(Vec::new());
        };
        let items = rep
            .items
            .iter()
            .flatten()
            .filter(|i| i.role.as_deref() == Some("layer_solid"));
        self.parts(&id, items, true)
    }

    /// The layer each part of [`Evaluated::layer_parts`] belongs to, as a position in `layers`.
    /// An item that gives a whole number of solids for each layer (a plane for each slope of a
    /// roof, a cone for each corner) gives them layer by layer; any other item gives one solid
    /// for each layer.
    pub fn layer_indices(&self, lod: Lod) -> Result<Vec<usize>, Error> {
        let id = format!("model.{}", lod_suffix(lod));
        let Some(rep) = self.object.def.representation(&id) else {
            return Ok(Vec::new());
        };
        let layers = match self.ev.eval("layers") {
            Ok(opo_feel::Value::List(ls)) => ls.len(),
            _ => 0,
        };
        let mut out = Vec::new();
        for item in rep
            .items
            .iter()
            .flatten()
            .filter(|i| i.role.as_deref() == Some("layer_solid"))
        {
            let count = self.parts(&id, [item], true)?.len();
            let each = if layers > 0 && count % layers == 0 {
                count / layers
            } else {
                1
            };
            out.extend((0..count).map(|j| j / each.max(1)));
        }
        Ok(out)
    }

    /// The exact solids of representation items (voids left out), as parts. `id` names the
    /// representation in errors.
    fn parts<'r>(
        &self,
        id: &str,
        items: impl IntoIterator<Item = &'r opo_model::RepresentationItem>,
        with_layers: bool,
    ) -> Result<Vec<Part>, Error> {
        let mut out = Vec::new();
        for item in items {
            if item.role.as_deref() == Some("void")
                || (!with_layers && item.role.as_deref() == Some("layer_solid"))
            {
                continue;
            }
            for (index, g) in self
                .ev
                .items(&item.geometry)
                .map_err(err)?
                .into_iter()
                .enumerate()
            {
                if g.solid().is_none() && !matches!(g.shape, opo_recipe::Shape::Face(_)) {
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
                // With `flat_solids: closed` a difference of flat solids is one closed solid
                // for each connected piece, all parts of this item (proposal 0060).
                for body in self.ev.flat_bodies(&item.geometry, index, &body) {
                    out.push(Part {
                        body: self.mirrored(&body),
                        material: material_key(item, &self.ev, &g)?,
                        part: item.part.clone(),
                        category: item.category,
                    });
                }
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
        self.plan_cut_in("plan", lod)
    }

    fn plan_cut_in(&self, prefix: &str, lod: Lod) -> Result<Vec<Part>, Error> {
        let id = format!("{prefix}.{}", lod_suffix(lod));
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
        self.parts(&d.from, items, true)
    }

    /// Whether the plan at a level of detail also shows the edges below the cut, seen from above
    /// (`derive.method` is `project` or `cut_or_project`). An application draws them as thin
    /// lines from the parts of [`Evaluated::plan_cut`], as the plan of one object does.
    pub fn plan_projects(&self, lod: Lod) -> bool {
        self.plan_projects_in("plan", lod)
    }

    /// As [`Evaluated::plan_projects`], for the plan of the floor the object arrives at
    /// ([`Evaluated::plan_above`]).
    pub fn plan_above_projects(&self, lod: Lod) -> bool {
        self.plan_projects_in("plan_above", lod)
    }

    fn plan_projects_in(&self, prefix: &str, lod: Lod) -> bool {
        let id = format!("{prefix}.{}", lod_suffix(lod));
        self.object
            .def
            .representation(&id)
            .and_then(|r| r.derive.as_ref())
            .is_some_and(|d| {
                matches!(
                    d.method,
                    opo_model::DeriveMethod::Project | opo_model::DeriveMethod::CutOrProject
                )
            })
    }

    /// The height a plan at a level of detail is cut at: its own `derive.cut_height` where it
    /// has one (proposal 0056), else the view's, which is `None` here so that the application
    /// uses its own `Context::cut_height`. Cut [`Evaluated::plan_cut`] at this height.
    pub fn plan_cut_height(&self, lod: Lod) -> Option<f64> {
        self.plan_cut_height_in("plan", lod)
    }

    fn plan_cut_height_in(&self, prefix: &str, lod: Lod) -> Option<f64> {
        let id = format!("{prefix}.{}", lod_suffix(lod));
        let d = self.object.def.representation(&id)?.derive.as_ref()?;
        d.cut_height.as_ref()?;
        Some(opo_recipe::derive::plan_cut_height(&self.ev, d))
    }

    /// The plan of the floor this object arrives at (`plan_above`, proposal 0057): the object
    /// seen from above at that floor, a stair going down. Gives the same things as the plan of
    /// the object's own floor, for the same level of detail. An object with no `plan_above`
    /// at that level of detail gives an error that names it, not an empty drawing. Only an
    /// application that asks for it gets this drawing; [`Evaluated::plan_cut`] and the other
    /// plan calls are not affected.
    pub fn plan_above(&self, lod: Lod) -> Result<PlanAbove, Error> {
        let id = format!("plan_above.{}", lod_suffix(lod));
        if self.object.def.representation(&id).is_none() {
            return Err(Error(format!(
                "the object has no representation {id} (the plan of the floor it arrives at)"
            )));
        }
        Ok(PlanAbove {
            cut: self.plan_cut_in("plan_above", lod)?,
            cut_height: self.plan_cut_height_in("plan_above", lod),
            symbols: self.plan_symbols_in("plan_above", lod)?,
            texts: self.plan_texts_in("plan_above", lod)?,
        })
    }

    /// The opening this object needs in the slab of the floor above it (`Level::Upper`) or
    /// of the floor below it (`Level::Lower`), as exact outlines in the object's own plan
    /// coordinates (proposal 0068). The outline is the plan area of what the object puts
    /// through that floor: the part of a stair above the headroom line, with its rails and
    /// posts, and the well between flights. Corners are square and arcs stay arcs.
    /// `clearance` grows every outline by that distance on all sides (metres, 0 for none);
    /// outlines that touch after growing become one. Empty where the object has no such
    /// opening (`host.slab_opening.upper` or `.lower` names no geometry). An error that names
    /// the step where the geometry is not a region made from curves.
    pub fn slab_opening(&self, level: Level, clearance: f64) -> Result<Vec<Profile>, Error> {
        let key = match level {
            Level::Upper => "upper",
            Level::Lower => "lower",
        };
        let step = self
            .object
            .def
            .host
            .as_ref()
            .and_then(|h| h.extra.get("slab_opening"))
            .and_then(|s| s.get(key))
            .and_then(Json::as_str);
        let Some(step) = step else {
            return Ok(Vec::new());
        };
        if !clearance.is_finite() || clearance < 0.0 {
            return Err(Error(format!(
                "slab_opening: the clearance must be 0 or more, not {clearance}"
            )));
        }
        let mut items = self.ev.items(step).map_err(err)?;
        if items
            .iter()
            .any(|g| !matches!(g.exact, Some(Exact::Profile { .. })))
        {
            return Err(Error(format!(
                "slab_opening.{key}: step {step} is not a region made from curves"
            )));
        }
        if clearance > 0.0 {
            items = opo_recipe::offset_regions(items, clearance).map_err(err)?;
        }
        let flips = self.flips();
        Ok(items
            .into_iter()
            .filter_map(|g| match g.exact {
                Some(Exact::Profile { profile, .. }) => Some(match flips {
                    [false, false] => profile,
                    m => profile.mapped(&|p| opo_recipe::host::mirror_point(p, m)),
                }),
                _ => None,
            })
            .collect())
    }

    /// The cut to make in the slab of one floor for this object (proposal 0068), as the user
    /// decided it in `cut` (the object's `slab_cut` for that level; `None` counts as
    /// [`CutMode::None`]): the outlines to cut, in the object's own plan coordinates, and the
    /// warnings. `Auto` gives [`Evaluated::slab_opening`] with `clearance`. `Edited` gives the
    /// stored outline exactly (no clearance) and never changes it; it warns when the automatic
    /// outline is no longer the one the user edited from, and when the stored outline leaves
    /// part of the automatic outline uncovered. `None` gives nothing.
    pub fn resolve_slab_opening(
        &self,
        level: Level,
        cut: Option<&SlabCut>,
        clearance: f64,
    ) -> Result<SlabOpening, Error> {
        let Some(cut) = cut else {
            return Ok(SlabOpening::default());
        };
        match cut.mode {
            CutMode::None => Ok(SlabOpening::default()),
            CutMode::Auto => Ok(SlabOpening {
                outlines: self.slab_opening(level, clearance)?,
                warnings: Vec::new(),
            }),
            CutMode::Edited => {
                if cut.outline.is_empty() {
                    return Err(Error(
                        "slab_cut: mode edited needs a stored outline".to_owned(),
                    ));
                }
                let now = self.slab_opening(level, 0.0)?;
                let mut warnings = Vec::new();
                // Compared as areas: a micro-difference from a move or a turn is not a change.
                let changed = Profile::uncovered_area(&now, &cut.auto_outline)
                    + Profile::uncovered_area(&cut.auto_outline, &now);
                if changed > 1e-6 {
                    warnings.push(format!(
                        "slab_cut: the object changed since its cut was edited ({changed:.3} m² of its opening differs)"
                    ));
                }
                let missing = Profile::uncovered_area(&now, &cut.outline);
                if missing > 1e-4 {
                    warnings.push(format!(
                        "slab_cut: the edited cut leaves {missing:.3} m² of the object's opening uncovered (headroom or the object itself may meet the slab)"
                    ));
                }
                Ok(SlabOpening {
                    outlines: cut.outline.clone(),
                    warnings,
                })
            }
        }
    }

    /// The opening this object cuts in its host, as one exact solid, or `None` if it cuts
    /// none.
    pub fn void(&self) -> Result<Option<Body>, Error> {
        self.void_of("void")
    }

    /// The opening this object cuts in its second wall (proposal 0072), written in the
    /// object's own frame, or `None` if it has none.
    pub fn void2(&self) -> Result<Option<Body>, Error> {
        self.void_of("void2")
    }

    fn void_of(&self, key: &str) -> Result<Option<Body>, Error> {
        let step = self
            .object
            .def
            .host
            .as_ref()
            .and_then(|h| {
                if key == "void" {
                    h.void.as_ref()
                } else {
                    h.extra.get(key)
                }
            })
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

    /// The main opening of this object in the plane of a curtain wall it is hosted in (proposal
    /// 0059): the outline of its void as `[distance along the run, height]`, the object's origin
    /// standing `at` along the run and its z = 0 at `height`. Of the solids of the void the one
    /// with the largest outline is taken: the notches a window's void has for sill boards and
    /// reveals are left out, because a curtain wall has no wall depth for them. Arcs are
    /// sampled finely, so an arched head keeps its shape. An error that names the problem
    /// where the object has no void.
    pub fn curtain_hole(&self, at: f64, height: f64) -> Result<Vec<[f64; 2]>, Error> {
        let Some(void) = self.void()? else {
            return Err(Error(
                "the object declares no void, so it cannot be hosted in a curtain wall".into(),
            ));
        };
        let polys = opo_recipe::wrap::void_outline(&void, [0.0, 0.0], [1.0, 0.0], at);
        let area = |p: &Vec<[f64; 2]>| {
            let n = p.len();
            (0..n)
                .map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1])
                .sum::<f64>()
                .abs()
                / 2.0
        };
        let best = polys
            .into_iter()
            .filter(|p| p.len() >= 3)
            .max_by(|a, b| area(a).total_cmp(&area(b)))
            .ok_or_else(|| {
                Error("the object's void has no outline in the plane of the run".into())
            })?;
        Ok(best.into_iter().map(|q| [q[0], q[1] + height]).collect())
    }

    /// The symbols and areas of the plan at a level of detail that are not cut from the 3D:
    /// the object's own 2D items, and the overlay items the level-of-detail table draws (a
    /// door's swing, opening lines, its open leaf as a hatched area). Where the plan is derived
    /// from the 3D, the application cuts [`Evaluated::plan_cut`] for the rest (its live plans).
    pub fn plan_symbols(&self, lod: Lod) -> Result<Vec<DrawingItem>, Error> {
        self.plan_symbols_in("plan", lod)
    }

    /// The symbols and areas of the object's reflected ceiling plan at a level of detail
    /// (proposal 0049): the items of its `rcp.<lod>` representation, in the object's own
    /// coordinates. Empty where the object has none; the application then draws what it
    /// draws for an object without a ceiling symbol (its outline seen from below).
    pub fn rcp_symbols(&self, lod: Lod) -> Result<Vec<DrawingItem>, Error> {
        self.plan_symbols_in("rcp", lod)
    }

    fn plan_symbols_in(&self, prefix: &str, lod: Lod) -> Result<Vec<DrawingItem>, Error> {
        let id = format!("{prefix}.{}", lod_suffix(lod));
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
                        let probe = item.clone().with_material(h.clone());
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

    /// The texts the plan at a level of detail draws (a stair's `UP` or `DN` at the start of
    /// its walkline), each with its position, angle and height on paper, in the order of the
    /// plan's items. [`Evaluated::plan_symbols`] has the curves and areas of the same plan; the
    /// two together are everything the plan draws that is not cut from the 3D.
    pub fn plan_texts(&self, lod: Lod) -> Result<Vec<PlanText>, Error> {
        self.plan_texts_in("plan", lod)
    }

    fn plan_texts_in(&self, prefix: &str, lod: Lod) -> Result<Vec<PlanText>, Error> {
        let id = format!("{prefix}.{}", lod_suffix(lod));
        let Some(rep) = self.object.def.representation(&id) else {
            return Ok(Vec::new());
        };
        let table = opo_model::LodTable::default();
        let m = self.flips();
        let mut out = Vec::new();
        for item in opo_recipe::derive::drawn_items(rep, &table) {
            for g in self.ev.items(&item.geometry).map_err(err)? {
                if let opo_recipe::Shape::Text {
                    plane: opo_recipe::Plane::Xy,
                    at,
                    value,
                    height,
                } = &g.shape
                {
                    out.push(PlanText {
                        value: value.clone(),
                        at: opo_recipe::host::mirror_point([at[0], at[1], 0.0], m),
                        angle: 0.0,
                        height_mm: height * 1000.0,
                        class: item.class.as_ref().map(kind_name),
                        role: item.role.clone(),
                        category: item.category,
                    });
                }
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

    /// The values this wall provides to an object placed at distance `at` along its path,
    /// with its curvature there (proposal 0073): `radius`, `face_front_radius` and
    /// `face_back_radius`, signed (positive when the wall bends towards the object's front),
    /// and `null` where the wall is straight. Pass the result as the host when evaluating
    /// the object, so that it can refuse or change shape on a curve.
    pub fn provides_hosted(&self, at: f64) -> Result<Map<String, Json>, Error> {
        let plan = opo_recipe::joins::WallPlan::from_evaluation(&self.ev).map_err(err)?;
        Ok(opo_recipe::chord::with_curvature(
            &self.provides()?,
            plan.curve.as_ref(),
            at,
        ))
    }

    /// The values a host (a wall) provides to the objects placed in it (proposal 0004).
    pub fn provides(&self) -> Result<Map<String, Json>, Error> {
        opo_recipe::host::provides(&self.object.def, &self.ev).map_err(err)
    }
}

/// What an object hosted in two walls at a corner is evaluated with (proposal 0072).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct CornerHosts {
    /// The corner of the two walls, in plan.
    pub corner: opo_recipe::corner::Corner,
    /// The host map to pass to [`Object::evaluate`]: wall 1's values seen from the side the
    /// object faces, measured from the zero point (the facing face is at `y = 0`), with
    /// `host2` (the same for wall 2) and `corner` (`angle` in degrees, below 180 an outside
    /// corner) inside it.
    pub host: Map<String, Json>,
}

/// The values for an object hosted in `wall1` and `wall2`, which meet at a corner. `others`
/// are the other walls of the scene (a third wall at the corner is refused). Refused, with a
/// message, as [`opo_recipe::corner::find`] says.
pub fn corner_hosts(
    wall1: &Evaluated,
    wall2: &Evaluated,
    others: &[&Evaluated],
) -> Result<CornerHosts, Error> {
    let plan = |w: &Evaluated| opo_recipe::joins::WallPlan::from_evaluation(&w.ev).map_err(err);
    let (p1, p2) = (plan(wall1)?, plan(wall2)?);
    let others: Vec<opo_recipe::joins::WallPlan> =
        others.iter().map(|w| plan(w)).collect::<Result<_, _>>()?;
    let refs: Vec<&opo_recipe::joins::WallPlan> = others.iter().collect();
    let h1 = wall1.provides()?;
    let facing_back = h1.get("exterior").and_then(Json::as_str) == Some("back");
    let corner = opo_recipe::corner::find(&p1, &p2, facing_back, &refs).map_err(err)?;
    let h2 = wall2.provides()?;
    let host = opo_recipe::corner::hosts(&h1, &h2, &corner, facing_back);
    Ok(CornerHosts { corner, host })
}

/// A wall of a scene after joining, with the openings of its hosted objects cut out.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct SceneWall {
    /// The wall as one closed solid (decision 0028).
    pub body: Body,
    /// Its layers in plan where it is cut, for hatching, with material keys: one entry per
    /// layer of the wall type, front to back, as finished areas (the openings already cut
    /// out; an empty union where nothing of a layer is left).
    pub layers: Vec<(Profile, Option<String>)>,
    /// Its layers after the cuts between elements (proposal 0011), as solids with their
    /// volumes, in the order of `layers`. Empty when the scene has no other element (unless the
    /// wall has a list of added and subtracted solids, proposal 0047: the layers are then the
    /// wall's own, less the openings and with the list) and for a wall along an arc. The openings are taken as prisms at the plan's cut height.
    pub cut: Vec<CutPart>,
    /// What a vertical section across the wall needs (see [`SceneWall::section`]); `None` for
    /// a wall along an arc.
    pub section: Option<WallSection>,
    /// What the engine did that the user should know: a top line it could not use, an opening
    /// cut off by the top line (proposal 0019). Empty when there is nothing to say.
    pub notes: Vec<String>,
    /// Each layer's volume as `[gross, net]` in m³, in the order of `layers`: the layer's part
    /// of the joined wall before the openings, and after the openings and the cuts between
    /// elements (proposal 0021, weights by layer). Empty when it is not measured exactly: a
    /// wall along an arc, or one whose joins differ with height.
    pub layer_volumes: Vec<[f64; 2]>,
    /// For a wall with a list of added and subtracted solids (proposal 0047): the wall's solid as
    /// an IFC file holds it, which is the solid before its openings (they are elements of their
    /// own) with the list applied; what the list adds is already cut by the openings through its
    /// whole depth (proposal 0058), so the openings of the file void the rest. `None` for a wall without an effective list: the file holds
    /// the solid of `body` before its openings, as always.
    pub listed: Option<Body>,
}

/// The layers of a wall and its voids, as a vertical section across the wall needs them
/// (proposal 0010).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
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
    /// The wall's list of added and subtracted solids (proposal 0047), each entry that had an
    /// effect, in list order, as straight-edged convex pieces. A section is cut by them.
    #[serde(skip)]
    pub solids: Vec<(opo_recipe::solids::Op, Vec<opo_recipe::convex::Convex>)>,
    /// The position (from 1) of the core layer, where an added solid is drawn as one part of
    /// the hatch; `None` when the wall has no core layer (an added solid then joins every layer
    /// it overlaps as a whole outline).
    pub core: Option<usize>,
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
        // Added and subtracted solids (proposal 0047), in order: a subtract is taken out of every
        // layer, an add is united into the core layer and taken out of the others.
        if !s.solids.is_empty() {
            let (pt, d) = opo_recipe::joins::point_at(&s.path, at);
            for (op, pieces) in &s.solids {
                let cut = opo_recipe::solids::vertical_section(pieces, pt, d);
                if cut.0.is_empty() {
                    continue;
                }
                for (k, a) in areas.iter_mut().enumerate() {
                    let whole = s.core.is_none() || s.core == Some(k + 1);
                    *a = match (op, whole) {
                        (opo_recipe::solids::Op::Add, true) => {
                            opo_recipe::joins::union_exact(a, &cut)
                        }
                        _ => opo_recipe::joins::difference_exact(a, &cut),
                    };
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
#[non_exhaustive]
pub struct SceneObject {
    /// Its solids.
    pub parts: Vec<Part>,
    /// Its plan symbols.
    pub symbols: Vec<DrawingItem>,
    /// The solids its plan is cut from ([`Evaluated::plan_cut`]).
    pub plan_cut: Vec<Part>,
    /// The opening it cuts in its wall, placed (already cut from the wall's body).
    pub void: Option<Body>,
    /// The opening it cuts in its second wall, placed (already cut from that wall's body), for
    /// an object hosted in two walls (proposal 0072).
    pub void2: Option<Body>,
    /// What could not be done for it (a window across the ridge, for example).
    pub warnings: Vec<String>,
}

/// A scene built: walls and the objects in them, in world coordinates.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Scene {
    /// The walls, in the order given.
    pub walls: Vec<SceneWall>,
    /// The hosted objects, in the order given.
    pub objects: Vec<SceneObject>,
    /// The other elements (slabs, columns…) in the order given, with their layers cut
    /// (proposal 0011).
    pub elements: Vec<SceneElement>,
}

/// An object placed in a slab, covering or roof of a scene (proposal 0048). It is evaluated
/// with the values its host provides ([`Evaluated::provides`]), which give it `host.top`,
/// `host.bottom` and `host.thickness`; it names the host by its place in the `others` of the
/// scene, so a ceiling is a host only when the object says so. Nothing is moved: the object's
/// z is its own, read from the host's `bottom` by an input with `from: "bottom"`.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AreaPlacement<'a, 'b> {
    /// The evaluated object.
    pub object: &'b Evaluated<'a>,
    /// Index of its host in the `others` of the scene.
    pub host: usize,
    /// Where the object's origin lies in plan (the host's own coordinates), in metres.
    pub at: [f64; 2],
    /// The turn of the object about the vertical axis, in degrees, counter-clockwise.
    pub angle: f64,
    /// How far the object's origin is above the host's own z = 0, in metres (the base of a
    /// curtain wall, which a hosted door or window stands on). Not used in a roof face.
    pub elevation: f64,
    /// For an object in a face of a pitched roof (proposal 0061): the frame of the face at
    /// its place. Then `at` is not used and `angle` turns the object in the face.
    pub frame: Option<RoofFrame>,
    /// How warnings call the object (default: its type).
    pub label: Option<String>,
}

impl<'a, 'b> AreaPlacement<'a, 'b> {
    /// An object in the element `host`, at a point, not turned.
    pub fn new(object: &'b Evaluated<'a>, host: usize, at: [f64; 2]) -> AreaPlacement<'a, 'b> {
        AreaPlacement {
            object,
            host,
            at,
            angle: 0.0,
            elevation: 0.0,
            frame: None,
            label: None,
        }
    }

    /// How far the object stands above z = 0, in metres.
    #[must_use]
    pub fn with_elevation(mut self, elevation: f64) -> Self {
        self.elevation = elevation;
        self
    }

    /// An object in a face of a pitched roof (proposal 0061), where [`roof_frame`] says.
    pub fn in_roof(
        object: &'b Evaluated<'a>,
        host: usize,
        frame: RoofFrame,
    ) -> AreaPlacement<'a, 'b> {
        AreaPlacement {
            object,
            host,
            at: [frame.origin[0], frame.origin[1]],
            angle: 0.0,
            elevation: 0.0,
            frame: Some(frame),
            label: None,
        }
    }

    /// The name warnings call the object by.
    #[must_use]
    pub fn with_label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }

    /// The turn of the object about the vertical axis, in degrees.
    #[must_use]
    pub fn with_angle(mut self, angle: f64) -> Self {
        self.angle = angle;
        self
    }
}

/// Where the distance `at` of a [`Placement`] is measured from (proposal 0026).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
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
#[non_exhaustive]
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
    /// A second wall that meets the first at a corner (proposal 0072): the object is hosted in
    /// both, always at the corner (`at` is not used), and cuts the second wall with its
    /// `void2`. See [`corner_hosts`].
    pub wall2: Option<usize>,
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
            wall2: None,
        }
    }

    /// Host the object in a second wall that meets the first at a corner (proposal 0072).
    #[must_use]
    pub fn with_second_wall(mut self, wall2: usize) -> Self {
        self.wall2 = Some(wall2);
        self
    }

    /// Height of the object's z = 0 above the wall's bottom.
    #[must_use]
    pub fn with_height(mut self, height: f64) -> Self {
        self.height = height;
        self
    }

    /// Offset of the object across the wall, added to its seat.
    #[must_use]
    pub fn with_offset(mut self, offset: f64) -> Self {
        self.offset = offset;
        self
    }

    /// Where `at` is measured from.
    #[must_use]
    pub fn with_from(mut self, from: Anchor) -> Self {
        self.from = from;
        self
    }

    /// The straight width of the opening in a wall along an arc.
    #[must_use]
    pub fn with_width(mut self, width: f64) -> Self {
        self.width = Some(width);
        self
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

/// The cutter of the top face of a wall along an arc: a prism that covers the polyline of its
/// path, widened by the wall's thickness (see `face_cutter`).
fn arc_face_cutter(
    plan: &opo_recipe::joins::WallPlan,
    face: &opo_recipe::top_line::Face,
    base: f64,
    reach: f64,
) -> Option<Body> {
    let wide = plan.thickness + plan.left.abs() + 0.1;
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in &plan.path {
        lo = [lo[0].min(p[0] - wide), lo[1].min(p[1] - wide)];
        hi = [hi[0].max(p[0] + wide), hi[1].max(p[1] + wide)];
    }
    let rect = opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
        opo_recipe::LineString::from(vec![
            (lo[0], lo[1]),
            (hi[0], lo[1]),
            (hi[0], hi[1]),
            (lo[0], hi[1]),
        ]),
        vec![],
    )]);
    face_cutter(plan, face, &rect, base, reach)
}

/// The frame of a wall's top face (proposal 0024): the start of its path and the unit direction
/// of the path there. A path with arcs has its exact tangent, not that of its polyline.
fn face_frame(plan: &opo_recipe::joins::WallPlan) -> ([f64; 2], [f64; 2]) {
    match &plan.curve {
        Some(c) => {
            let (p, t) = (c.point_at(0.0), c.tangent_at(0.0));
            ([p[0], p[1]], [t[0], t[1]])
        }
        None => (plan.path[0], opo_recipe::joins::point_at(&plan.path, 0.0).1),
    }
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
    let (p0, u) = face_frame(plan);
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

/// The stretch of a wall's path an opening covers, from its start to its end, for the notes
/// about openings that reach past the top line, the top face or the bottom line. On a straight
/// leg that is the opening's own extent along the path; in a wall along an arc it is the stretch
/// between the two ends of its chord. `bounds` is the opening's box in the scene, `o` and `d`
/// the origin and direction of its frame.
fn opening_span(
    chord: &Option<opo_recipe::chord::Chord>,
    plan: &opo_recipe::joins::WallPlan,
    at: f64,
    (lo, hi): ([f64; 3], [f64; 3]),
    o: [f64; 2],
    d: [f64; 2],
) -> Result<(f64, f64), Error> {
    if let (Some(c), Some(curve)) = (chord, &plan.curve) {
        let u = opo_recipe::chord::half_span(curve, at, c.width).map_err(err)?;
        return Ok((at - u, at + u));
    }
    Ok([lo[0], hi[0]]
        .iter()
        .flat_map(|x| [lo[1], hi[1]].map(|y| at + (x - o[0]) * d[0] + (y - o[1]) * d[1]))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(v), b.max(v))
        }))
}

/// The height of the top face above the wall's base at a point of the plan. The face is one
/// plane, in the frame of the first leg of the path (proposal 0024).
fn face_at_point(
    plan: &opo_recipe::joins::WallPlan,
    face: &opo_recipe::top_line::Face,
    at: [f64; 2],
) -> f64 {
    let (p0, u) = face_frame(plan);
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
    let (p0, u) = face_frame(plan);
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
///
/// This is the simplest call. For joins, other elements or objects in slabs, build a
/// [`SceneInput`] and call [`build_scene_with`].
pub fn build_scene(
    walls: &[&Evaluated<'_>],
    objects: &[Placement<'_, '_>],
    lod: Lod,
) -> Result<Scene, Error> {
    build_scene_with(&SceneInput::new(lod).with_walls(walls).with_objects(objects))
}

/// What goes into a scene, for [`build_scene_with`]. [`SceneInput::new`] takes the level of
/// detail; everything else is empty until set with a `with_*` method, so a feature added later
/// does not break callers.
///
/// - `walls`: joined in plan (proposal 0006); the wall placed first runs through at a butt.
/// - `objects`: placed in the walls.
/// - `others`: the other elements of the scene, slabs, columns and the like (proposal 0011).
///   Where elements share space, one keeps it and the other loses it, layer by layer, by the
///   table of the proposal ([`cuts`]); each wall's cut layers are in [`SceneWall::cut`] and
///   each other element's in [`Scene::elements`]. A wall that loses something is cut in its
///   solid too. `others` must be passed in a stable order: where the table says "the one
///   listed first", that is the one first in `others`. An element whose layers are not prisms
///   (an arc, a slope) is left whole and cuts nothing. Walls along arcs are left whole too.
/// - `area_objects`: objects placed in the slabs, coverings and roofs of `others` (proposal
///   0048): each cuts its host by its own void, as far as the void goes. They come in
///   [`Scene::objects`] after those placed in walls, in the order given.
/// - `joins`: the application's choice of how walls meet at some wall ends (proposal 0009):
///   `none`, `mitre` or `butt`.
/// - `whole`: pairs of elements that the application wants left whole, as positions in the
///   list of all elements: the walls first, then `others`.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct SceneInput<'a> {
    /// The walls.
    pub walls: &'a [&'a Evaluated<'a>],
    /// The objects placed in the walls.
    pub objects: &'a [Placement<'a, 'a>],
    /// The other elements.
    pub others: &'a [&'a Evaluated<'a>],
    /// The objects placed in the other elements.
    pub area_objects: &'a [AreaPlacement<'a, 'a>],
    /// The level of detail.
    pub lod: Lod,
    /// The application's join choices.
    pub joins: &'a [opo_recipe::joins::JoinOverride],
    /// Pairs of elements left whole.
    pub whole: &'a [(usize, usize)],
}

impl<'a> SceneInput<'a> {
    /// An empty scene at `lod`.
    pub fn new(lod: Lod) -> Self {
        SceneInput {
            walls: &[],
            objects: &[],
            others: &[],
            area_objects: &[],
            lod,
            joins: &[],
            whole: &[],
        }
    }

    /// Set the walls.
    pub fn with_walls(mut self, walls: &'a [&'a Evaluated<'a>]) -> Self {
        self.walls = walls;
        self
    }

    /// Set the objects placed in the walls.
    pub fn with_objects(mut self, objects: &'a [Placement<'a, 'a>]) -> Self {
        self.objects = objects;
        self
    }

    /// Set the other elements (slabs, columns and the like).
    pub fn with_others(mut self, others: &'a [&'a Evaluated<'a>]) -> Self {
        self.others = others;
        self
    }

    /// Set the objects placed in the other elements.
    pub fn with_area_objects(mut self, area_objects: &'a [AreaPlacement<'a, 'a>]) -> Self {
        self.area_objects = area_objects;
        self
    }

    /// Set how walls meet at some ends.
    pub fn with_joins(mut self, joins: &'a [opo_recipe::joins::JoinOverride]) -> Self {
        self.joins = joins;
        self
    }

    /// Set the pairs of elements left whole.
    pub fn with_whole(mut self, whole: &'a [(usize, usize)]) -> Self {
        self.whole = whole;
        self
    }
}

/// Build a scene from a [`SceneInput`]; see there for what each part does. This is the one
/// way to build a scene with joins, other elements or objects in them.
pub fn build_scene_with(input: &SceneInput<'_>) -> Result<Scene, Error> {
    let SceneInput {
        walls,
        objects,
        others,
        area_objects,
        lod,
        joins,
        whole,
    } = *input;
    for a in area_objects {
        if a.host >= others.len() {
            return Err(Error(format!(
                "an object names element {}, which is not in the scene",
                a.host
            )));
        }
    }
    // The joins saved on the walls (proposal 0046), before the application's own.
    let saved: Vec<_> = walls
        .iter()
        .map(|w| opo_recipe::joins::saved_joins(&w.ev))
        .collect();
    let joins = opo_recipe::joins::with_saved_joins(&saved, joins);
    let joins = joins.as_slice();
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
    let (joined, mut arc_joins) = opo_recipe::curve_join::join_all(&plans, joins).map_err(err)?;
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
            // A top face (proposal 0024) cuts the wall along an arc as it cuts any wall: one
            // plane, in the frame of the start of the path. The cutter covers the polyline of the
            // path, widened by the wall's thickness.
            let body = match &faces[wi] {
                Some(f) => match arc_face_cutter(&plans[wi], f, bottom, top - bottom) {
                    Some(cutter) => Body::Difference {
                        from: Box::new(body),
                        minus: vec![cutter],
                    },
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
                layer_volumes: Vec::new(),
                listed: None,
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
                // The face is part of the wall's own solid: it goes inside the `from` of the
                // difference that the openings are added to later, so a reader that takes
                // `from` as the wall before its openings still sees the face.
                Some(cutter) => Body::Difference {
                    from: Box::new(cut_from(body, cutter)),
                    minus: Vec::new(),
                },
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
            layer_volumes: Vec::new(),
            listed: None,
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
    // The same openings as bands across the wall, for the solids a list adds (proposal 0058).
    let mut through: Vec<Vec<elements::Through>> = vec![Vec::new(); walls.len()];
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
        // An object in two walls stands at their corner (proposal 0072).
        let corner = match p.wall2 {
            Some(w2) => {
                let wall2 = walls.get(w2).ok_or_else(|| {
                    Error(format!(
                        "an object names wall {w2}, which is not in the scene"
                    ))
                })?;
                if w2 == p.wall {
                    return Err(Error(
                        "a corner object needs two different walls: wall and wall2 are the same"
                            .into(),
                    ));
                }
                let def = p.object.object().definition();
                if !def
                    .host
                    .as_ref()
                    .is_some_and(|h| h.extra.contains_key("hosts2"))
                {
                    return Err(Error(format!(
                        "`{}` cannot stand in two walls: it does not declare `hosts2`",
                        def.object.id
                    )));
                }
                let others: Vec<&Evaluated> = walls
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != p.wall && *i != w2)
                    .map(|(_, w)| *w)
                    .collect();
                Some(corner_hosts(wall, wall2, &others)?.corner)
            }
            None => None,
        };
        let at = match &corner {
            Some(c) => c.at,
            None => p.distance(wall)?,
        };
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
        // At a corner the object's origin is the zero point, on the facing face: no seat.
        let seat = if corner.is_some() {
            p.offset
        } else {
            p.object.seat(&host) + p.offset
        };
        let (o, d) = match (&corner, &chord) {
            (Some(c), _) => (c.origin, c.x),
            (None, Some(c)) => (c.middle, c.direction),
            (None, None) => opo_recipe::joins::point_at(&plans[p.wall].path, at),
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
            && corner.is_none()
            && let Some((lo, hi)) = opo_recipe::chord::bounds(void)
        {
            let along = opening_span(&chord, &plans[p.wall], at, (lo, hi), o, d)?;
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
            && corner.is_none()
            && let Some(void) = &placed_void
            && let Some((lo, hi)) = opo_recipe::chord::bounds(void)
        {
            let along = opening_span(&chord, &plans[p.wall], at, (lo, hi), o, d)?;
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
                            base + face_at_point(&plans[p.wall], f, at)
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
        // An opening that does not fit in its wall: above the top of a flat wall, below its
        // bottom, or past an end of its path. It is cut as given; the note says so.
        if let (Some(void), None, None) = (&placed_void, &chord, &corner)
            && let Some((lo, hi)) = opo_recipe::chord::bounds(void)
        {
            let plan = &plans[p.wall];
            let name = p.object.object.def.object.name.clone();
            if top_lines[p.wall].is_none() && plan.top.is_finite() && hi[2] > plan.top + 1e-9 {
                scene_walls[p.wall].notes.push(format!(
                    "{name} at {at:.3} m along the wall reaches {:.3} m, above the top of the wall ({:.3} m): it does not fit",
                    hi[2], plan.top
                ));
            }
            if bottom_lines[p.wall].is_none()
                && plan.bottom.is_finite()
                && lo[2] < plan.bottom - 1e-9
            {
                scene_walls[p.wall].notes.push(format!(
                    "{name} at {at:.3} m along the wall starts at {:.3} m, below the bottom of the wall ({:.3} m): it does not fit",
                    lo[2], plan.bottom
                ));
            }
            if let Some((rlo, rhi)) = raw_void.as_ref().and_then(opo_recipe::chord::bounds) {
                let length: f64 = plan
                    .path
                    .windows(2)
                    .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
                    .sum();
                let (from, to) = (at + rlo[0], at + rhi[0]);
                if from < -1e-9 || to > length + 1e-9 {
                    scene_walls[p.wall].notes.push(format!(
                        "{name} between {from:.3} m and {to:.3} m along the wall goes past an end of the wall (0 to {length:.3} m): it does not fit"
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
                    && lo[2] + 1e-6 < h
                    && h < hi[2] - 1e-6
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
                // An opening that does not reach the cut height (a niche or a duct hole high in
                // the wall) has no footprint there: its footprint at its own mid height is what
                // the solids of the layers are cut by.
                let foot_v = match raw_void.as_ref().and_then(opo_recipe::chord::bounds) {
                    Some((lo, hi)) if foot.0.is_empty() => opo_recipe::host::void_footprint(
                        &p.object.object.def,
                        &p.object.ev,
                        o,
                        d,
                        seat,
                        (lo[2] + hi[2]) / 2.0,
                    )
                    .map_err(err)?,
                    _ => foot.clone(),
                };
                match &raw_void {
                    // An opening with notches: each solid is cut from the pieces by itself.
                    Some(Body::Union { of }) if of.len() > 1 => {
                        let size = |b: &Body| {
                            opo_recipe::chord::bounds(b).map_or(0.0, |(lo, hi)| {
                                (hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2])
                            })
                        };
                        let biggest = of.iter().map(size).fold(0.0, f64::max);
                        for solid in of {
                            let Some((lo, hi)) = opo_recipe::chord::bounds(solid) else {
                                continue;
                            };
                            // The opening itself, where the cut height meets it, keeps its
                            // exact footprint (an arch is not a box).
                            if size(solid) >= biggest && lo[2] <= h && h <= hi[2] {
                                push_void(
                                    &mut void_boxes,
                                    &mut through,
                                    p.wall,
                                    &foot_v,
                                    (o, d),
                                    lo[2] + lift,
                                    hi[2] + lift,
                                );
                                continue;
                            }
                            let ring: Vec<(f64, f64)> = [
                                [lo[0], lo[1]],
                                [hi[0], lo[1]],
                                [hi[0], hi[1]],
                                [lo[0], hi[1]],
                            ]
                            .iter()
                            .map(|q| {
                                let w = place([q[0], q[1], 0.0]);
                                (w[0], w[1])
                            })
                            .collect();
                            let rect = opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
                                opo_recipe::LineString::from(ring),
                                vec![],
                            )]);
                            push_void(
                                &mut void_boxes,
                                &mut through,
                                p.wall,
                                &rect,
                                (o, d),
                                lo[2] + lift,
                                hi[2] + lift,
                            );
                        }
                    }
                    Some(v) => {
                        if let Some((lo, hi)) = opo_recipe::chord::bounds(v) {
                            push_void(
                                &mut void_boxes,
                                &mut through,
                                p.wall,
                                &foot_v,
                                (o, d),
                                lo[2] + lift,
                                hi[2] + lift,
                            );
                        }
                    }
                    None => {}
                }
                if corner.is_none() {
                    opening = Some((p.wall, foot, o, d));
                }
            }
        }
        let mut placed_void2: Option<Body> = None;
        // The second wall of a corner object is cut by `void2`, written in the object's own
        // frame and placed like the first void (proposal 0072).
        if let Some(w2) = p.wall2
            && corner.is_some()
            && let Some(v2) = p.object.void2()?
        {
            if let Some((_, hi1)) = raw_void.as_ref().and_then(opo_recipe::chord::bounds) {
                let len1 = opo_recipe::corner::length(&plans[p.wall].path);
                if hi1[0] > len1 + 1e-6 {
                    return Err(Error(format!(
                        "a corner object reaches {:.3} m past the far end of wall {}",
                        hi1[0] - len1,
                        p.wall
                    )));
                }
            }
            let placed2 = v2.mapped(&place);
            let placed2_world = placed2.clone();
            placed_void2 = Some(placed2.clone());
            let wall2_cut = &mut scene_walls[w2];
            wall2_cut.body = cut_from(
                std::mem::replace(&mut wall2_cut.body, Body::Union { of: Vec::new() }),
                placed2,
            );
            let h = opo_recipe::derive::cut_height(&walls[w2].ev) - lift;
            let foot2 = opo_recipe::host::void2_footprint(
                &p.object.object.def,
                &p.object.ev,
                o,
                d,
                seat,
                h,
            )
            .map_err(err)?;
            for (area, _) in &mut layer_areas[w2] {
                *area = opo_recipe::joins::difference_exact(area, &foot2);
            }
            // A vertical section across the second wall sees the opening (proposal 0072):
            // along its path from the corner, through it.
            if let Some(c) = &corner
                && let Some((lo, hi)) = opo_recipe::chord::bounds(&placed2_world)
            {
                let travel = if c.at2 < 1e-9 {
                    c.x2
                } else {
                    [-c.x2[0], -c.x2[1]]
                };
                let along = [lo[0], hi[0]]
                    .iter()
                    .flat_map(|x| {
                        [lo[1], hi[1]].map(|y| {
                            c.at2 + (x - c.meeting[0]) * travel[0] + (y - c.meeting[1]) * travel[1]
                        })
                    })
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                        (a.min(v), b.max(v))
                    });
                // An opening that reaches past the far end of a wall is refused, not cut off.
                let len2 = opo_recipe::corner::length(&plans[w2].path);
                let past = if c.at2 < 1e-9 {
                    along.1 - len2
                } else {
                    -along.0
                };
                if past > 1e-6 {
                    return Err(Error(format!(
                        "a corner object reaches {past:.3} m past the far end of wall {w2}"
                    )));
                }
                section_voids[w2].push((
                    [along.0, along.1],
                    opo_recipe::wrap::SectionVoid {
                        z: [lo[2], hi[2]],
                        frame: None,
                        across: None,
                        outline: opo_recipe::wrap::void_outline(
                            &placed2_world,
                            c.meeting,
                            travel,
                            c.at2,
                        ),
                        notch: false,
                    },
                ));
            }
            if let Some((lo, hi)) = opo_recipe::chord::bounds(&v2) {
                push_void(
                    &mut void_boxes,
                    &mut through,
                    w2,
                    &foot2,
                    (o, d),
                    lo[2] + lift,
                    hi[2] + lift,
                );
            }
        }
        let mut parts: Vec<Part> = p
            .object
            .model(lod)?
            .into_iter()
            .map(|mut part| {
                part.body = part.body.mapped(&place);
                part
            })
            .collect();
        // In a wall along one arc, casings are scribed to its faces (proposal
        // 0013 §4): the wall's faces curve away from the flat boards or stand in them.
        if let (Some(c), Some(curve)) = (&chord, &plans[p.wall].curve)
            && let [opo_feel::curve::Piece::Arc(arc)] = curve.pieces.as_slice()
        {
            let ccw = arc.normal()[2] > 0.0;
            let radius = |off: f64| if ccw { arc.r - off } else { arc.r + off };
            let (ra, rb) = (radius(wall_front), radius(wall_back));
            for part in &mut parts {
                // Sill boards lie in notches of the opening's void: scribed only where they
                // stand outside them.
                if part.part.as_deref().is_some_and(|n| n.contains("Sill")) {
                    if let Some(void) = &placed_void
                        && let Some(body) = opo_recipe::chord::scribe_to_notches(
                            &part.body,
                            void,
                            [arc.c[0], arc.c[1]],
                            (ra.min(rb), ra.max(rb)),
                        )
                    {
                        part.body = body;
                    }
                    continue;
                }
                // Casings and surrounds stand against a face. (Sill boards lie partly in the opening, in
                // notches of the wall's void: left as they are for now.)
                let board = part
                    .part
                    .as_deref()
                    .is_some_and(|n| n.contains("Casing") || n.contains("Surround"));
                if !board {
                    continue;
                }
                let Some((lo, hi)) = opo_recipe::chord::bounds(&part.body) else {
                    continue;
                };
                if let Some(body) = opo_recipe::chord::scribe(
                    &part.body,
                    c,
                    [arc.c[0], arc.c[1]],
                    (ra.min(rb), ra.max(rb)),
                    (lo[2] - 0.01, hi[2] + 0.01),
                ) {
                    part.body = body;
                }
            }
        }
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
            && let Some(raw) = &raw_void
        {
            // Each solid of the void is cut from the layers as it is: an opening with notches
            // for sill boards is not its box. The largest solid is the opening itself (the
            // layers wrap round it); the others are notches.
            let mut solids: Vec<&Body> = Vec::new();
            fn flat<'b>(b: &'b Body, out: &mut Vec<&'b Body>) {
                match b {
                    Body::Union { of } => of.iter().for_each(|x| flat(x, out)),
                    other => out.push(other),
                }
            }
            flat(raw, &mut solids);
            let size = |b: &Body| {
                opo_recipe::chord::bounds(b).map_or(0.0, |(lo, hi)| {
                    (hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2])
                })
            };
            let main = solids
                .iter()
                .enumerate()
                .max_by(|a, b| size(a.1).total_cmp(&size(b.1)))
                .map(|(k, _)| k);
            for (k, solid) in solids.iter().enumerate() {
                let Some((lo, hi)) = opo_recipe::chord::bounds(solid) else {
                    continue;
                };
                // Along the wall x of the object is the distance from `at`; across it y is the
                // offset from the path, towards the front, by the seat.
                let along = [at + lo[0], at + hi[0]];
                let across = [lo[1] + seat, hi[1] + seat];
                let through = across[0] <= wall_back + 1e-6 && across[1] >= wall_front - 1e-6;
                let is_main = Some(k) == main;
                section_voids[p.wall].push((
                    along,
                    opo_recipe::wrap::SectionVoid {
                        z: [lo[2] + lift, hi[2] + lift],
                        frame: if is_main && corner.is_none() {
                            frame
                        } else {
                            None
                        },
                        across: (!through).then_some(across),
                        outline: opo_recipe::wrap::void_outline(&solid.mapped(&place), o, d, at),
                        notch: !is_main,
                    },
                ));
            }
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
            void2: placed_void2,
            warnings: Vec::new(),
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
    let joined_arc: Vec<bool> = arc_joins.iter().map(|a| a.is_some()).collect();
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
            solids: Vec::new(),
            core: None,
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
    // A wall along an arc that is cut (by a top face, proposal 0024, or by openings that do not go
    // through its whole height): each layer is the wall's layer cut by the same solids as the
    // wall, so that sections show the wall above and below a window and under a sloping top, and
    // each layer has its volume.
    for (i, sw) in scene_walls.iter_mut().enumerate() {
        if plans[i].curve.is_none() || joined_arc[i] || !sw.cut.is_empty() {
            continue;
        }
        let Body::Difference { minus, .. } = &sw.body else {
            continue;
        };
        if minus.is_empty() {
            continue;
        }
        let minus = minus.clone();
        let (Some(bottom), Some(top)) = (
            walls[i].value("bottom").ok().and_then(|v| v.as_f64()),
            walls[i].value("top").ok().and_then(|v| v.as_f64()),
        ) else {
            continue;
        };
        let mut approximate = false;
        let mut made = Vec::new();
        for (k, (profile, material)) in sw.layers.iter().enumerate() {
            let Ok(whole) = exact_layer(walls[i], k) else {
                made.clear();
                break;
            };
            let Some(layer) = whole.extruded(opo_recipe::Plane::Xy, bottom, top) else {
                made.clear();
                break;
            };
            let body = minus.iter().cloned().fold(layer, cut_from);
            // The exact volume, where the engine has one. A layer with an opening that does not
            // go through the whole height has none yet under a face: it is measured on the arc
            // drawn as 512 chords (within about 4 parts in a million), and the wall says so.
            let volume = match opo_recipe::solids::strict_volume(&body) {
                Ok(v) => v,
                Err(_) => {
                    approximate = true;
                    opo_recipe::solids::strict_volume(&body.faceted(512)).unwrap_or(0.0)
                }
            };
            made.push(CutPart {
                material: material.clone(),
                body,
                volume,
                footprint: profile.clone(),
                trimmed: None,
                layer: k,
            });
        }
        sw.cut = made;
        if approximate {
            sw.notes.push(
                "the volume of a layer of a wall along an arc with an opening that does not go through the whole height under a top face, or with a window, is measured on the arc drawn as 512 chords, not exactly"
                    .into(),
            );
        }
    }
    // Added and subtracted solids (proposal 0047), worked out on the wall as it is after its
    // joins and openings. A solid that is added joins the core layer before the cuts between
    // elements, so the openings of its wall (through its whole depth) and the other elements cut
    // it as they cut that layer (proposal 0058). The subtracts are applied after the cuts, below.
    let mut problems_of: Vec<Vec<String>> = vec![Vec::new(); scene_walls.len()];
    let mut pre: Vec<Option<opo_recipe::solids::Worked>> =
        (0..scene_walls.len()).map(|_| None).collect();
    let mut added: Vec<Vec<opo_recipe::solids::Added>> = vec![Vec::new(); scene_walls.len()];
    for (i, sw) in scene_walls.iter().enumerate() {
        let Some(list) = walls[i].solid_list() else {
            continue;
        };
        let (entries, mut problems) = opo_recipe::solids::parse(&list);
        pre[i] = opo_recipe::solids::work_out(entries, &sw.body, &mut problems);
        if let (Some(worked), None) = (&pre[i], &plans[i].curve) {
            let mut mine = worked.added();
            // A wall under a top line or a top face, or over a bottom line, has them cut what it
            // adds, as it cuts its own layers.
            let shape = shaped::WallShape {
                plan: &plans[i],
                line: top_lines[i].as_ref(),
                under: bottom_lines[i].as_ref(),
                face: faces[i].as_ref(),
                base: walls[i]
                    .value("bottom")
                    .ok()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0),
                top: plans[i].top,
            };
            if shape.is_shaped() {
                mine = trim_added(&shape, mine);
                pre[i] = Some(
                    worked.with_cut(
                        mine.iter()
                            .map(|a| (a.index, (a.body.clone(), a.pieces.clone())))
                            .collect(),
                    ),
                );
                mine.retain(|a| !a.pieces.is_empty());
            }
            added[i] = mine;
        }
        problems_of[i] = problems;
    }
    let (mut elements, left) = if others.is_empty() {
        // No other element: only the openings of the wall cut what the list adds.
        let left = (0..scene_walls.len())
            .map(|i| {
                added[i]
                    .iter()
                    .map(|a| AddedLeft {
                        index: a.index,
                        left: through_cut(a.body.clone(), a.pieces.clone(), &through[i]),
                    })
                    .collect()
            })
            .collect();
        (Vec::new(), left)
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
            (&top_lines, &bottom_lines, &faces),
            &added,
            &through,
        )?
    };
    // The list on the wall as it is after the cuts. A subtract is one more cutter of the wall's
    // solid; the plan layers lose its section at the plan cut; the layers cut between elements,
    // the vertical section and the volume of each layer follow the same list below.
    let mut lists: Vec<Option<(opo_recipe::solids::Worked, Vec<Body>, f64)>> =
        (0..scene_walls.len()).map(|_| None).collect();
    for (i, sw) in scene_walls.iter_mut().enumerate() {
        let Some(uncut) = pre[i].take() else {
            sw.notes.append(&mut problems_of[i]);
            continue;
        };
        let mut problems = std::mem::take(&mut problems_of[i]);
        // What was cut from the wall before the list: its openings and the cuts of the others.
        let before = match &sw.body {
            Body::Difference { minus, .. } => minus.clone(),
            _ => Vec::new(),
        };
        // The solid of an IFC file: before the openings, with the list. An IFC opening is an
        // element of its own that voids the wall, so what the list adds is cut by the openings
        // of the wall here, through its whole depth, and the file holds what the engine builds.
        let leaf = match &sw.body {
            Body::Difference { from, .. } => from.as_ref().clone(),
            b => b.clone(),
        };
        let for_ifc = uncut.with_cut(
            added[i]
                .iter()
                .map(|a| {
                    (
                        a.index,
                        through_cut(a.body.clone(), a.pieces.clone(), &through[i]),
                    )
                })
                .collect(),
        );
        let worked = uncut.with_cut(left[i].iter().map(|l| (l.index, l.left.clone())).collect());
        for position in worked.vanished() {
            problems.push(format!(
                "solids: entry {position} (add): nothing of the solid is left after the openings \
                 of the wall and the cuts between elements, so it is not drawn"
            ));
        }
        if let Some(body) = worked.apply_to_body(&sw.body, &mut problems) {
            sw.body = body;
            sw.listed = for_ifc.apply_to_body(&leaf, &mut Vec::new()).or(Some(leaf));
            let z = opo_recipe::derive::cut_height(&walls[i].ev);
            let core = walls[i]
                .value("core_index")
                .ok()
                .and_then(|v| v.as_f64())
                .map(|n| n as usize);
            let role_of = |k: usize| {
                if core.is_none() || core == Some(k + 1) {
                    opo_recipe::solids::AreaRole::Whole
                } else {
                    opo_recipe::solids::AreaRole::Layer
                }
            };
            for (k, (profile, _)) in sw.layers.iter_mut().enumerate() {
                let Some(area) = profile.to_polygons() else {
                    continue;
                };
                let area = opo_recipe::solids::apply_to_area(&area, &worked, z, role_of(k));
                *profile = if area.0.is_empty() {
                    Profile::Union { of: Vec::new() }
                } else {
                    Profile::polygons(&area)
                };
            }
            // A wall with no other element to be cut by has no cut layers; with a list it gets
            // its layers whole (less the openings), so that the list can work on them and a
            // section of the wall is drawn from the wall as built. A wall under a top line, a
            // bottom line or a top face keeps what it had.
            if sw.cut.is_empty()
                && plans[i].curve.is_none()
                && top_lines[i].is_none()
                && bottom_lines[i].is_none()
                && faces[i].is_none()
            {
                if let (Some(bottom), Some(top)) = (
                    walls[i].value("bottom").ok().and_then(|v| v.as_f64()),
                    walls[i].value("top").ok().and_then(|v| v.as_f64()),
                ) {
                    let whole = opo_recipe::cuts::Element::from_wall(&joined[i], bottom, top);
                    for (k, (layer, (_, material, _))) in
                        whole.layers.iter().zip(&joined[i].layers).enumerate()
                    {
                        let now = elements::with_voids(&elements::whole(layer), &void_boxes[i]);
                        sw.cut.push(CutPart {
                            material: material.clone(),
                            body: elements::solid(&now),
                            volume: elements::volume(&now),
                            footprint: elements::footprint(&now),
                            trimmed: None,
                            layer: k,
                        });
                    }
                }
            }
            // The layers after the cuts between elements, as the drawings of the others see
            // them: each loses the entries that overlap it, the core layer gains what is added.
            for part in &mut sw.cut {
                let gains = role_of(part.layer) == opo_recipe::solids::AreaRole::Whole;
                if let Some(pieces) = &part.trimmed {
                    if let Some(now) = worked.apply_to_pieces(pieces, gains) {
                        part.volume = now.iter().map(opo_recipe::convex::Convex::volume).sum();
                        part.footprint = footprint_of_pieces(&now);
                        part.trimmed = Some(now);
                    }
                } else if let Some((body, now)) = worked.apply_to_solid(&part.body, gains) {
                    // The volume is exact, or the layer is left as it was and the wall says so.
                    match opo_recipe::solids::strict_volume(&body) {
                        Ok(v) => part.volume = v,
                        Err(why) => {
                            problems.push(format!(
                                "solids: a layer of the wall cut by other elements could not be \
                                 measured exactly with the list ({why}); it is as before the list"
                            ));
                            continue;
                        }
                    }
                    part.body = body;
                    part.footprint = footprint_of_pieces(&now);
                    // A section is drawn from the straight-edged pieces: a solid that is a
                    // difference has no other form for the drawing.
                    part.trimmed = Some(now);
                }
            }
            if let Some(section) = &mut sw.section {
                section.solids = worked.entries();
                section.core = core;
            }
            sw.notes.push(
                "the wall's list of added and subtracted solids is in its solid, its plan layers, \
                 its layers where it meets other elements, its vertical section and the volume of \
                 each layer (proposal 0047)"
                    .into(),
            );
            lists[i] = Some((worked, before, uncut.added_volume()));
        }
        sw.notes.extend(problems);
    }
    // Each layer's volume, gross and net (proposal 0021), where the joins are the same at every
    // height: the layer's region over the wall's height, and the same less everything cut from
    // the wall (the openings and the cuts between elements).
    for (i, sw) in scene_walls.iter_mut().enumerate() {
        if plans[i].curve.is_some() || joined[i].pieces.len() > 1 {
            continue;
        }
        let (Some(bottom), Some(top)) = (
            walls[i].value("bottom").ok().and_then(|v| v.as_f64()),
            walls[i].value("top").ok().and_then(|v| v.as_f64()),
        ) else {
            continue;
        };
        // What was cut from the wall without the list: the list is applied to each layer below.
        let minus = match (&lists[i], &sw.body) {
            (Some((_, before, _)), _) => before.clone(),
            (None, Body::Difference { minus, .. }) => minus.clone(),
            _ => Vec::new(),
        };
        let core = walls[i]
            .value("core_index")
            .ok()
            .and_then(|v| v.as_f64())
            .map(|n| n as usize);
        let mut volumes = Vec::new();
        for (k, (region, _, _)) in joined[i].layers.iter().enumerate() {
            let Some(layer) =
                Profile::polygons(region).extruded(opo_recipe::Plane::Xy, bottom, top)
            else {
                volumes.clear();
                break;
            };
            let mut gross = layer.volume();
            let mut left = if minus.is_empty() {
                layer
            } else {
                Body::Difference {
                    from: Box::new(layer),
                    minus: minus.clone(),
                }
            };
            let mut net = left.volume();
            // The list (proposal 0047): the layer loses every entry that overlaps it, and the
            // core layer (or the only one) gains what is added, as the wall's solid does. The
            // volume is exact, or the layers are not measured (the list says why in the notes).
            if let Some((worked, _, uncut_added)) = &lists[i] {
                let gains = core.is_none() || core == Some(k + 1);
                if let Some((body, _)) = worked.apply_to_solid(&left, gains) {
                    left = body;
                    match opo_recipe::solids::strict_volume(&left) {
                        Ok(v) => net = v,
                        Err(why) => {
                            sw.notes.push(format!(
                                "solids: the volume of each layer is not given: layer {} cannot be \
                                 measured exactly with the list ({why})",
                                k + 1
                            ));
                            volumes.clear();
                            break;
                        }
                    }
                } else if gains && worked.adds() {
                    net = left.volume() + worked.added_volume();
                }
                if gains {
                    gross += uncut_added;
                }
            }
            volumes.push([gross, net]);
        }
        sw.layer_volumes = volumes;
    }
    for a in area_objects {
        scene_objects.push(areas::place(a, &mut elements[a.host], lod)?);
    }
    Ok(Scene {
        walls: scene_walls,
        objects: scene_objects,
        elements,
    })
}

/// Record an opening of a wall as a prism for the cuts between elements, and as a band across
/// the wall that goes through the whole depth of whatever the list of the wall adds (proposal
/// 0058). `at` is the point of the wall's path where the opening stands and the direction along
/// the wall there.
fn push_void(
    void_boxes: &mut [Vec<elements::Void>],
    through: &mut [Vec<elements::Through>],
    wall: usize,
    foot: &opo_recipe::MultiPolygon<f64>,
    at: ([f64; 2], [f64; 2]),
    low: f64,
    high: f64,
) {
    void_boxes[wall].push((foot.clone(), low, high));
    if let Some(band) = elements::Through::of(foot, at.0, at.1, low, high) {
        through[wall].push(band);
    }
}

/// The plan footprint of straight-edged convex solids: the union of their outlines in plan.
fn footprint_of_pieces(pieces: &[opo_recipe::convex::Convex]) -> Profile {
    let layer = opo_recipe::cuts::CutLayer {
        pieces: Vec::new(),
        volume: 0.0,
        solids: Some(pieces.to_vec()),
        beaten_by: Vec::new(),
    };
    elements::footprint_of(&layer)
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

/// The top lines, bottom lines and top faces of the walls of a scene, in the walls' order.
type WallShapes<'a> = (
    &'a [Option<opo_recipe::top_line::TopLine>],
    &'a [Option<opo_recipe::top_line::TopLine>],
    &'a [Option<opo_recipe::top_line::Face>],
);

/// The solids a wall's list adds, cut to the wall's own shape (proposal 0058): under its top line
/// and top face and over its bottom line. The pieces are clipped exactly; the exact solid loses
/// the prisms above the line and the face and below the bottom line.
fn trim_added(
    sh: &shaped::WallShape<'_>,
    added: Vec<opo_recipe::solids::Added>,
) -> Vec<opo_recipe::solids::Added> {
    added
        .into_iter()
        .map(|mut a| {
            let pieces: Vec<opo_recipe::convex::Convex> =
                a.pieces.iter().flat_map(|c| sh.trim_added(c)).collect();
            a.body = shape_cutters(sh, &a.pieces)
                .into_iter()
                .fold(a.body, cut_from);
            a.pieces = pieces;
            a
        })
        .collect()
}

/// The solids above the top line and the top face of a wall and below its bottom line, over the
/// plan area of `pieces`, to be cut from a solid the wall's list adds.
fn shape_cutters(sh: &shaped::WallShape<'_>, pieces: &[opo_recipe::convex::Convex]) -> Vec<Body> {
    let p0 = sh.plan.path[0];
    let u = opo_recipe::joins::point_at(&sh.plan.path, 0.0).1;
    let n = [-u[1], u[0]];
    let (mut b, mut z) = (
        [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ],
        (f64::INFINITY, f64::NEG_INFINITY),
    );
    for q in pieces.iter().flat_map(|p| p.points()) {
        let (dx, dy) = (q[0] - p0[0], q[1] - p0[1]);
        let (s, t) = (dx * u[0] + dy * u[1], dx * n[0] + dy * n[1]);
        b = [b[0].min(s), b[1].max(s), b[2].min(t), b[3].max(t)];
        z = (z.0.min(q[2]), z.1.max(q[2]));
    }
    if !b.iter().all(|v| v.is_finite()) {
        return Vec::new();
    }
    let b = [b[0] - 0.5, b[1] + 0.5, b[2] - 0.5, b[3] + 0.5];
    let world = |s: f64, t: f64| [p0[0] + u[0] * s + n[0] * t, p0[1] + u[1] * s + n[1] * t];
    let across = b[3] - b[2];
    let section = |outline: Vec<[f64; 2]>| {
        let points: Vec<[f64; 3]> = outline
            .iter()
            .map(|q| {
                let w = world(q[0], b[2]);
                [w[0], w[1], q[1]]
            })
            .collect();
        Body::Extrusion {
            outer: opo_recipe::exact::Loop::polygon(&points),
            holes: Vec::new(),
            direction: [n[0] * across, n[1] * across, 0.0],
        }
    };
    let mut out = Vec::new();
    if let Some(line) = sh.line {
        let mut outline: Vec<[f64; 2]> = line
            .top_between(b[0], b[1])
            .into_iter()
            .map(|q| [q[0], sh.base + q[1]])
            .collect();
        let high = outline.iter().fold(z.1, |m, q| m.max(q[1])) + 1.0;
        outline.extend([[b[1], high], [b[0], high]]);
        out.push(section(outline));
    }
    if let Some(under) = sh.under {
        let mut outline: Vec<[f64; 2]> = under
            .top_between(b[0], b[1])
            .into_iter()
            .map(|q| [q[0], sh.base + q[1]])
            .collect();
        let low = outline.iter().fold(z.0, |m, q| m.min(q[1])) - 1.0;
        outline.extend([[b[1], low], [b[0], low]]);
        out.push(section(outline));
    }
    if let Some(face) = sh.face {
        let rect = opo_recipe::MultiPolygon(vec![opo_recipe::Polygon::new(
            opo_recipe::LineString::from(
                [(b[0], b[2]), (b[1], b[2]), (b[1], b[3]), (b[0], b[3])]
                    .iter()
                    .map(|(s, t)| {
                        let w = world(*s, *t);
                        (w[0], w[1])
                    })
                    .collect::<Vec<_>>(),
            ),
            vec![],
        )]);
        if let Some(c) = face_cutter(sh.plan, face, &rect, sh.base, z.1 - sh.base) {
            out.push(c);
        }
    }
    out
}

/// One layer of a shaped wall (a top line, a bottom line, a top face) as an exact solid: its plan
/// region between the wall's base and flat top, under the line and the face.
fn shaped_layer_body(
    sh: &shaped::WallShape<'_>,
    region: &opo_recipe::MultiPolygon<f64>,
) -> Result<Body, Error> {
    let pieces = [(sh.base, sh.top, region.clone())];
    let body = match (sh.line, sh.under) {
        (None, None) => Profile::polygons(region)
            .extruded(opo_recipe::Plane::Xy, sh.base, sh.top)
            .ok_or_else(|| Error("a wall could not be extruded".into()))?,
        (line, under) => {
            let flat = opo_recipe::top_line::TopLine::flat(sh.top - sh.base);
            top_line_body(sh.plan, line.unwrap_or(&flat), under, sh.base, &pieces)?
        }
    };
    Ok(match sh.face {
        Some(f) => match face_cutter(sh.plan, f, region, sh.base, sh.top - sh.base) {
            Some(cutter) => cut_from(body, cutter),
            None => body,
        },
        None => body,
    })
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
    shapes: WallShapes<'_>,
    added: &[Vec<opo_recipe::solids::Added>],
    through: &[Vec<elements::Through>],
) -> Result<(Vec<SceneElement>, Vec<Vec<AddedLeft>>), Error> {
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
        let (bottom, mut top) = heights(w)?;
        // Under a top line the wall reaches its highest point, which may be above the flat
        // height it was given; its layers are cut as high as the wall is.
        if shapes.0[spans.len()].is_some() && plan.top.is_finite() {
            top = top.max(plan.top);
        }
        spans.push((bottom, top));
        all.push(if plan.curve.is_some() {
            cuts::Element::new(cuts::Kind::Other, Vec::new())
        } else {
            let mut element = cuts::Element::from_wall(j, bottom, top);
            // A wall under a top line or a face, or over a bottom line, cuts the others as the
            // solid it is (proposals 0019 and 0024), not as a prism to its flat height.
            let shape = shaped::WallShape {
                plan,
                line: shapes.0[spans.len() - 1].as_ref(),
                under: shapes.1[spans.len() - 1].as_ref(),
                face: shapes.2[spans.len() - 1].as_ref(),
                base: bottom,
                top: plan.top,
            };
            if shape.is_shaped() {
                for layer in &mut element.layers {
                    layer.solid = Some(
                        cuts::region_solids(&layer.region, bottom, top)
                            .iter()
                            .flat_map(|c| shape.trim(c))
                            .collect(),
                    );
                }
            }
            // Each solid the wall's list adds (proposal 0058) joins the core layer: it is one
            // more core layer of the wall, so the cuts between elements cut it as they cut the
            // core layer.
            for a in &added[spans.len() - 1] {
                element.layers.push(added_layer(&a.pieces));
            }
            element
        });
    }
    let reads = others
        .iter()
        .map(|e| elements::read(e, lod))
        .collect::<Result<Vec<_>, _>>()?;
    all.extend(reads.iter().map(|r| r.element.clone()));
    let result = cuts::cut(&all, whole);
    // The original solid of a layer, by (element, layer), for the layers that cut it.
    let body_of = |(e, l): (usize, usize)| -> Option<Body> {
        if e < walls.len() {
            // A layer past those of the wall is a solid its list adds.
            if let Some(a) = l
                .checked_sub(joined[e].layers.len())
                .and_then(|j| added[e].get(j))
            {
                return Some(a.body.clone());
            }
            let layer = all[e].layers.get(l)?;
            elements::extruded(&layer.region, layer.bottom, layer.top)
        } else {
            reads[e - walls.len()].original.get(l).cloned()
        }
    };
    // What is left of each added solid: cut by the other elements as the core layer is, then
    // by the openings of its wall through its whole depth.
    let left: Vec<Vec<AddedLeft>> = (0..walls.len())
        .map(|i| {
            let n = joined[i].layers.len();
            added[i]
                .iter()
                .enumerate()
                .map(|(j, a)| {
                    let c = &result[i][n + j];
                    let pieces: Vec<opo_recipe::convex::Convex> = match &c.solids {
                        Some(s) => s.clone(),
                        None => c
                            .pieces
                            .iter()
                            .flat_map(|(lo, hi, r)| cuts::region_solids(r, *lo, *hi))
                            .collect(),
                    };
                    let body = elements::difference(&a.body, &c.beaten_by, &body_of);
                    AddedLeft {
                        index: a.index,
                        left: through_cut(body, pieces, &through[i]),
                    }
                })
                .collect()
        })
        .collect();
    for (i, sw) in scene_walls.iter_mut().enumerate() {
        if plans[i].curve.is_some() {
            continue;
        }
        // A wall under a top line or a face, or over a bottom line, is trimmed to its own shape
        // after the cuts (proposals 0019 and 0024).
        let shape = shaped::WallShape {
            plan: &plans[i],
            line: shapes.0[i].as_ref(),
            under: shapes.1[i].as_ref(),
            face: shapes.2[i].as_ref(),
            base: spans[i].0,
            top: plans[i].top,
        };
        let shape = shape.is_shaped().then_some(shape);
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
                let mut left: Vec<Convex> = solids.clone();
                for (foot, a, b) in &void_boxes[i] {
                    for v in cuts::region_solids(foot, *a, *b) {
                        left = left.iter().flat_map(|p| p.minus(&v)).collect();
                    }
                }
                let was = elements::with_voids(&elements::whole(layer), &void_boxes[i]);
                let from = match &shape {
                    Some(sh) => shaped_layer_body(sh, &layer.region)?,
                    None => elements::solid(&was),
                };
                let mut cut_layer = c.clone();
                cut_layer.volume = left.iter().map(Convex::volume).sum();
                let left_for_section = left.clone();
                cut_layer.solids = Some(left);
                sw.cut.push(CutPart {
                    material: material.clone(),
                    body: elements::difference(&from, &c.beaten_by, &body_of),
                    volume: cut_layer.volume,
                    footprint: elements::footprint_of(&cut_layer),
                    trimmed: shape.is_some().then(|| left_for_section.clone()),
                    layer: k,
                });
                let _ = k;
                continue;
            }
            let was = elements::with_voids(&elements::whole(layer), &void_boxes[i]);
            let now = elements::with_voids(&c.pieces, &void_boxes[i]);
            minus.extend(elements::minus(&was, &now));
            // A wall under a top line or a face keeps its own shape in a section, also where
            // nothing cut it: the layer's solids are trimmed to the wall's shape.
            let trimmed = shape.as_ref().map(|sh| {
                now.iter()
                    .flat_map(|(lo, hi, r)| cuts::region_solids(r, *lo, *hi))
                    .flat_map(|c| sh.trim(&c))
                    .collect::<Vec<_>>()
            });
            sw.cut.push(CutPart {
                material: material.clone(),
                body: elements::solid(&now),
                volume: elements::volume(&now),
                footprint: elements::footprint(&now),
                trimmed,
                layer: k,
            });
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
    Ok((
        reads
            .iter()
            .enumerate()
            .map(|(k, r)| elements::result(r, &result[walls.len() + k], &body_of))
            .collect(),
        left,
    ))
}

/// What is left of a solid the list of a wall adds, after the cuts of a scene (see
/// [`opo_recipe::solids::Worked::with_cut`]).
struct AddedLeft {
    /// The entry, as [`opo_recipe::solids::Added::index`].
    index: usize,
    /// Its exact solid and its pieces.
    left: (Body, Vec<opo_recipe::convex::Convex>),
}

/// The layer of the wall that a solid the list adds stands for in the cuts between elements:
/// a core layer of its own, made of the solid's pieces.
fn added_layer(pieces: &[opo_recipe::convex::Convex]) -> cuts::Layer {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in pieces {
        let [a, b] = p.bounds();
        for k in 0..3 {
            lo[k] = lo[k].min(a[k]);
            hi[k] = hi[k].max(b[k]);
        }
    }
    cuts::Layer {
        region: footprint_of_pieces(pieces)
            .to_polygons()
            .unwrap_or_else(|| opo_recipe::MultiPolygon(Vec::new())),
        bottom: lo[2],
        top: hi[2],
        core: true,
        solid: Some(pieces.to_vec()),
    }
}

/// A solid the list adds, cut by the openings of its wall through its whole depth, also where it
/// stands proud of the wall (proposal 0058).
fn through_cut(
    body: Body,
    pieces: Vec<opo_recipe::convex::Convex>,
    bands: &[elements::Through],
) -> (Body, Vec<opo_recipe::convex::Convex>) {
    let room: Vec<[f64; 2]> = pieces
        .iter()
        .flat_map(|p| p.points().map(|q| [q[0], q[1]]).collect::<Vec<_>>())
        .collect();
    let mut left = pieces;
    let mut minus = Vec::new();
    for band in bands {
        let Some((foot, lo, hi)) = band.prism(&room) else {
            continue;
        };
        let cutters = cuts::region_solids(&foot, lo, hi);
        let before = left.len();
        let hit = left
            .iter()
            .any(|p| cutters.iter().any(|c| p.meet(c).is_some()));
        let _ = before;
        if !hit {
            continue;
        }
        for c in &cutters {
            left = left.iter().flat_map(|p| p.minus(c)).collect();
        }
        if let Some(b) = elements::extruded(&foot, lo, hi) {
            minus.push(b);
        }
    }
    let body = if minus.is_empty() {
        body
    } else {
        match body {
            Body::Difference { from, minus: mut m } => {
                m.extend(minus);
                Body::Difference { from, minus: m }
            }
            b => Body::Difference {
                from: Box::new(b),
                minus,
            },
        }
    };
    (body, left)
}

#[cfg(test)]
mod nothing_tests {
    use super::*;

    #[test]
    fn an_extrusion_of_a_loop_without_area_is_nothing() {
        let flat = Loop::polygon(&[
            [1.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [1.0, 2.0, 0.0],
            [1.0, 0.0, 0.0],
        ]);
        let line = Body::Extrusion {
            outer: flat,
            holes: Vec::new(),
            direction: [0.0, 0.0, 1.0],
        };
        assert!(is_nothing(&line));
        let square = Loop::polygon(&[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]);
        let solid = Body::Extrusion {
            outer: square,
            holes: Vec::new(),
            direction: [0.0, 0.0, 1.0],
        };
        assert!(!is_nothing(&solid));
    }
}

#[cfg(test)]
mod cut_by_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_top_surface_is_raised_by_the_difference_of_the_storeys() {
        let top = json!([[0.0, 0.0, 3.0, 4.0, 0.0, 3.0, 4.0, 2.0, 4.0]]);
        let got = shifted_top_surface(&top, 2.5).unwrap();
        assert_eq!(
            got,
            vec![json!([0.0, 0.0, 5.5, 4.0, 0.0, 5.5, 4.0, 2.0, 6.5])]
        );
    }

    #[test]
    fn what_is_not_a_top_surface_says_so() {
        for bad in [
            json!(null),
            json!([]),
            json!([[1.0, 2.0]]),
            json!([["a", 1, 2]]),
        ] {
            let why = shifted_top_surface(&bad, 0.0).unwrap_err();
            assert!(why.contains("top surface"), "{why}");
        }
    }
}
