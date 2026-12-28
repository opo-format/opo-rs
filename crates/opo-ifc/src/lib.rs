//! Write a scene as an IFC 4.3 file (STEP, schema `IFC4X3_ADD2`), following the export
//! mapping of spec §7 (opo-rs#70).
//!
//! What is written:
//! - a project with SI units (metre, square and cubic metre, radian), one site, one building
//!   and its storeys, each with a name and an elevation ([`Options::storeys`]; without them,
//!   one storey at the context's elevation);
//! - each wall as an element of its type's IFC class (`IfcWall`), its solid uncut;
//! - each hosted object as an element of its type's IFC class (`IfcDoor`, `IfcWindow`…),
//!   with an `IfcOpeningElement` that voids its wall and that it fills;
//! - an object placed in a slab, covering or roof ([`AreaHosted`], proposal 0048) the same way:
//!   the host whole, an `IfcOpeningElement` for the void the object declares, the object that
//!   fills it; the host's net quantities lose what the void takes;
//! - every solid exactly: extrusions become `IfcExtrudedAreaSolid` over arbitrary profiles
//!   (lines as polylines, arcs as rational B-splines), unions and differences become
//!   `IfcBooleanResult`;
//! - parameters in the type's parameter property set (`opo::ifc.parameter_pset`), and the
//!   properties of `opo::ifc.property_sets` and `opo::ifc.properties`.
//!
//! - objects that stand on their own (slabs, columns, beams, stairs, railings…, see [`Free`]),
//!   each as an element of its class with its model's solids;
//! - one type object per object type and variant (`IfcDoorType`, `IfcWallType`…), declared by
//!   the project and related to its occurrences by `IfcRelDefinesByType`;
//! - the `values` of `opo::ifc.quantities` as `IfcElementQuantity` sets.
//!
//! - plan representations: the curves of plan symbols as an `Annotation` (`Annotation2D`)
//!   and the outlines of areas (a wall's layers, a symbol's hatched area) as a `FootPrint`
//!   (`Curve2D`), in a 2D `Plan` context with those two subcontexts (`PLAN_VIEW`).
//!
//! - materials: wall and slab layers as `IfcMaterialLayerSetUsage` (one `IfcMaterialLayerSet` per
//!   variant), the materials of other objects' parts as an `IfcMaterialConstituentSet`.
//! - quantities listed under `from_geometry` that exact solids give: gross and net volume, and
//!   weight (where every part's material has a density).
//!
//! - attribute-level properties (`bsi::ifc::prop::OverallHeight`, `OverallWidth`,
//!   `OperationType`/`PartitioningType`) as the attributes of doors, windows and their types.
//! - parts below an element that names a decomposition: the members and panels of an
//!   `IfcCurtainWall`, the flights, landings and handrail of an `IfcStair` (see `decompose`),
//!   related by `IfcRelAggregates`; the element keeps the plan, its parts the solids. Only for
//!   objects that stand on their own ([`Free`]).
//!
//! - a wall's lengths and areas (`Length`, `GrossFootprintArea`, `NetFootprintArea`,
//!   `GrossSideArea`, `NetSideArea`) and weights, from its solids and layers.
//!
//! - the lining and panel properties of doors and windows (`bsi::ifc::prop::Lining…`,
//!   `Panel…`) as `IfcDoorLiningProperties`, `IfcDoorPanelProperties` and their window
//!   counterparts.
//!
//! - objects other than walls: `GrossFootPrintArea` and `NetFootPrintArea` of an object with
//!   one part that is a vertical extrusion; a free object without plan symbols gets the
//!   outlines of its vertical extrusions as its `FootPrint`.
//!
//! - objects other than walls: the surface area of an object with one part that is an
//!   extrusion (`OuterSurfaceArea`, `GrossSurfaceArea`, `NetSurfaceArea`, `TotalSurfaceArea`;
//!   curved edges only when the extrusion is square to its profile), and `Length` of such an
//!   object when the extrusion is square to its profile (not for an `IfcSlab`).
//!
//! Not written: areas of objects with several parts or with revolved or cut solids.
//!
//! The same scene, options and seed always give the same file: GlobalIds are derived from
//! the seed and each entity's place in the scene.

mod instance;

pub use instance::{IfcEntry, PsetTemplates};

use std::collections::BTreeMap;
use std::fmt::Write as _;

use opo_engine::{
    Body, Context, DrawingItem, Evaluated, Loop, NurbsCurve, Part, Placement, Profile, build_scene,
};
use opo_model::Lod;
use serde_json::Value as Json;

/// A storey of the building.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Storey {
    /// Its name.
    pub name: String,
    /// Elevation of its floor level in metres. The heights of what stands on it are measured
    /// from it, so evaluate its walls and objects in a [`Context`] with the same
    /// `level_elevation`.
    pub elevation: f64,
}

impl Storey {
    /// A storey with a name and the elevation of its floor level, in metres.
    pub fn new(name: impl Into<String>, elevation: f64) -> Storey {
        Storey {
            name: name.into(),
            elevation,
        }
    }
}

/// What the application calls an element: its name, description and tag. A field left `None`
/// keeps the default (the object type's name and a number for the name; none for the others).
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Info {
    /// The element's `Name`.
    pub name: Option<String>,
    /// Its `Description`.
    pub description: Option<String>,
    /// Its `Tag` (the mark on the drawing, a number…).
    pub tag: Option<String>,
    /// The application's own id for the element, unique in the file. Its `GlobalId`, and
    /// those of its opening, its relations and its property sets, come from it, so they stay
    /// the same when elements are added, removed or put in another order. Without one they
    /// come from the element's place in its list.
    pub key: Option<String>,
    /// Properties the application adds to the element, each in a property set of its name
    /// (fields a user adds to an object). They come after the object's own, and replace one of
    /// the same set and name.
    pub properties: Vec<Property>,
    /// The IFC properties the project gives this instance, each checked against the IFC
    /// templates (proposal 0070, [`IfcEntry`]). They replace the object's property of the same
    /// set and name; an entry may also leave one out.
    pub ifc_properties: Vec<IfcEntry>,
}

impl Info {
    /// No name, description, tag or key: the defaults (same as [`Info::default`]).
    pub fn new() -> Info {
        Info::default()
    }

    /// The same, with the element's `Name`.
    pub fn with_name(mut self, name: impl Into<String>) -> Info {
        self.name = Some(name.into());
        self
    }

    /// The same, with its `Description`.
    pub fn with_description(mut self, description: impl Into<String>) -> Info {
        self.description = Some(description.into());
        self
    }

    /// The same, with its `Tag`.
    pub fn with_tag(mut self, tag: impl Into<String>) -> Info {
        self.tag = Some(tag.into());
        self
    }

    /// The same, with one of the project's own IFC properties for this instance (proposal 0070).
    pub fn with_ifc_property(mut self, entry: IfcEntry) -> Info {
        self.ifc_properties.push(entry);
        self
    }

    /// The same, with the application's own id for the element (see [`Info::key`]).
    pub fn with_key(mut self, key: impl Into<String>) -> Info {
        self.key = Some(key.into());
        self
    }

    /// The same, with one more property (see [`Info::properties`]).
    pub fn with_property(mut self, property: Property) -> Info {
        self.properties.push(property);
        self
    }
}

/// A property the application puts on an element, from [`Info::properties`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Property {
    /// The property set it goes in (`IfcPropertySet.Name`), made if there is none.
    pub set: String,
    /// The property's `Name`.
    pub name: String,
    /// Its value.
    pub value: PropertyValue,
}

impl Property {
    /// A property `name` in the property set `set`, with its value.
    pub fn new(set: impl Into<String>, name: impl Into<String>, value: PropertyValue) -> Property {
        Property {
            set: set.into(),
            name: name.into(),
            value,
        }
    }
}

/// The value of a [`Property`]. Lengths are in metres and angles in degrees, as everywhere
/// (decision 0005); the file gets its own units.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum PropertyValue {
    /// A text (`IfcLabel`).
    Text(String),
    /// A length in metres (`IfcLengthMeasure`).
    Length(f64),
    /// An angle in degrees (`IfcPlaneAngleMeasure`, in radians in the file).
    Angle(f64),
    /// A number without unit (`IfcReal`).
    Real(f64),
    /// A whole number (`IfcInteger`).
    Integer(i64),
    /// Yes or no (`IfcBoolean`).
    Bool(bool),
}

impl PropertyValue {
    fn measure(&self) -> String {
        match self {
            PropertyValue::Text(s) => format!("IFCLABEL({})", text(s)),
            PropertyValue::Length(v) => format!("IFCLENGTHMEASURE({})", real(*v)),
            PropertyValue::Angle(v) => format!("IFCPLANEANGLEMEASURE({})", real(v.to_radians())),
            PropertyValue::Real(v) => format!("IFCREAL({})", real(*v)),
            PropertyValue::Integer(v) => format!("IFCINTEGER({v})"),
            PropertyValue::Bool(b) => format!("IFCBOOLEAN({})", if *b { ".T." } else { ".F." }),
        }
    }
}

/// A wall of the building and the storey it stands on.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Wall<'a, 'b> {
    /// The evaluated wall.
    pub object: &'b Evaluated<'a>,
    /// Its storey: a place in [`Options::storeys`] (0 when there is only one).
    pub storey: usize,
    /// The storey whose walls it is joined with, when that is not its own: a wall that stands
    /// on one storey but belongs to the outer shell of another (an upper wall that meets a
    /// wall running up through the floor). Its object is then evaluated on that storey's
    /// level, with a base offset that lifts it to its own, and its heights are measured from
    /// that storey; the file still puts it in `storey`. `None`: joined with its own storey.
    pub join_storey: Option<usize>,
    /// Its name, description and tag.
    pub info: Info,
}

impl<'a, 'b> Wall<'a, 'b> {
    /// A wall on the first storey, with the default name.
    pub fn new(object: &'b Evaluated<'a>) -> Wall<'a, 'b> {
        Wall {
            object,
            storey: 0,
            join_storey: None,
            info: Info::default(),
        }
    }

    /// The same wall on another storey (a place in [`Options::storeys`]).
    pub fn with_storey(mut self, storey: usize) -> Wall<'a, 'b> {
        self.storey = storey;
        self
    }

    /// The same wall, joined with the walls of another storey (see [`Wall::join_storey`]).
    pub fn with_join_storey(mut self, storey: usize) -> Wall<'a, 'b> {
        self.join_storey = Some(storey);
        self
    }

    /// The same wall with a name, description and tag.
    pub fn with_info(mut self, info: Info) -> Wall<'a, 'b> {
        self.info = info;
        self
    }
}

/// An object placed in a wall (a door, a window…), with its name, description and tag.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Hosted<'a, 'b> {
    /// Where it stands in its wall.
    pub placement: Placement<'a, 'b>,
    /// Its name, description and tag.
    pub info: Info,
    /// How far the leaves stand from where the model has them, across the wall, in metres
    /// (positive towards the wall's left face, as the path runs): see [`Hosted::with_leaf_offset`].
    pub leaf_offset: f64,
}

impl<'a, 'b> Hosted<'a, 'b> {
    /// An object in a wall, with the default name.
    pub fn new(placement: Placement<'a, 'b>) -> Hosted<'a, 'b> {
        Hosted {
            placement,
            info: Info::default(),
            leaf_offset: 0.0,
        }
    }

    /// The same object with its leaves moved across the wall, in metres, apart from the frame
    /// (opo-rs#550): every part named `Leaf…` or `Sash…` (a door's leaves, a window's sashes) is
    /// moved by `offset` along the wall's thickness, positive towards the wall's left face as the
    /// path runs. The frame, every other part and the opening in the wall stay where they are.
    /// An application that places the leaves in the centre of the frame, at its exterior side or
    /// flush with its face gives the distance from where the model has them.
    pub fn with_leaf_offset(mut self, offset: f64) -> Hosted<'a, 'b> {
        self.leaf_offset = offset;
        self
    }

    /// The same object with a name, description and tag.
    pub fn with_info(mut self, info: Info) -> Hosted<'a, 'b> {
        self.info = info;
        self
    }
}

/// An error writing a scene.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<opo_engine::Error> for Error {
    fn from(e: opo_engine::Error) -> Error {
        Error(e.0)
    }
}

/// The IFC schema a file is written in.
///
/// Every entity, attribute and enumeration value the writer uses exists in both, so the two
/// files hold the same elements, geometry, names and quantities; only the schema name in the
/// header differs. Property sets that IFC 4.3 defines but IFC 4 only has as entities
/// (`Pset_DoorLiningProperties`, `Pset_DoorPanelProperties`, `Pset_WindowLiningProperties`)
/// are written as ordinary property sets with those names in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Schema {
    /// IFC 4.3 (`IFC4X3_ADD2`), the default.
    #[default]
    Ifc4x3,
    /// IFC 4 (`IFC4`, 4.0.2.1), for programs that read it better than 4.3.
    Ifc4,
}

impl Schema {
    /// The name in the file header's `FILE_SCHEMA`.
    pub fn name(self) -> &'static str {
        match self {
            Schema::Ifc4x3 => "IFC4X3_ADD2",
            Schema::Ifc4 => "IFC4",
        }
    }
}

/// How a scene is written.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Options {
    /// The IFC schema of the file.
    pub schema: Schema,
    /// Name of the project.
    pub project: String,
    /// Name of the site.
    pub site: String,
    /// Name of the building.
    pub building: String,
    /// Name of the one storey of a building without [`Options::storeys`].
    pub storey: String,
    /// The storey (its elevation places it; the scene's heights are measured from it).
    pub context: Context,
    /// The storeys of the building, each with a name and an elevation. Walls, and free
    /// objects, name the one they belong to by its place in this list ([`Wall::storey`],
    /// [`Free::storey`]); objects in a wall follow their wall. Empty: one storey, named
    /// [`Options::storey`], at the context's elevation.
    pub storeys: Vec<Storey>,
    /// Level of detail of the objects' solids.
    pub lod: Lod,
    /// Seed of the GlobalIds: the same seed gives the same ids, so a scene written again
    /// keeps them. Use one seed per project.
    pub seed: String,
    /// Time stamp for the file header (ISO 8601), empty for none.
    pub timestamp: String,
    /// The IFC property templates the `ifc_properties` of instances are checked against
    /// (proposal 0070). `None`: standard sets are not checked and the file says so.
    pub templates: Option<std::sync::Arc<PsetTemplates>>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            schema: Schema::default(),
            project: "Project".into(),
            site: "Site".into(),
            building: "Building".into(),
            storey: "Storey".into(),
            context: Context::default(),
            storeys: Vec::new(),
            lod: Lod::High,
            seed: "opo".into(),
            timestamp: String::new(),
            templates: None,
        }
    }
}

impl Options {
    /// The defaults (same as [`Options::default`]).
    pub fn new() -> Options {
        Options::default()
    }

    /// The same, with the IFC property templates that the `ifc_properties` of instances are
    /// checked against (proposal 0070).
    pub fn with_templates(mut self, templates: PsetTemplates) -> Options {
        self.templates = Some(std::sync::Arc::new(templates));
        self
    }

    /// The same, in another IFC schema.
    pub fn with_schema(mut self, schema: Schema) -> Options {
        self.schema = schema;
        self
    }

    /// The same, with the name of the project.
    pub fn with_project(mut self, project: impl Into<String>) -> Options {
        self.project = project.into();
        self
    }

    /// The same, with the name of the site.
    pub fn with_site(mut self, site: impl Into<String>) -> Options {
        self.site = site.into();
        self
    }

    /// The same, with the name of the building.
    pub fn with_building(mut self, building: impl Into<String>) -> Options {
        self.building = building.into();
        self
    }

    /// The same, with the name of the one storey (see [`Options::storey`]).
    pub fn with_storey(mut self, storey: impl Into<String>) -> Options {
        self.storey = storey.into();
        self
    }

    /// The same, with the storey's [`Context`].
    pub fn with_context(mut self, context: Context) -> Options {
        self.context = context;
        self
    }

    /// The same, with the storeys of the building (see [`Options::storeys`]).
    pub fn with_storeys(mut self, storeys: Vec<Storey>) -> Options {
        self.storeys = storeys;
        self
    }

    /// The same, with another level of detail.
    pub fn with_lod(mut self, lod: Lod) -> Options {
        self.lod = lod;
        self
    }

    /// The same, with the seed of the GlobalIds.
    pub fn with_seed(mut self, seed: impl Into<String>) -> Options {
        self.seed = seed.into();
        self
    }

    /// The same, with the time stamp of the file header (ISO 8601).
    pub fn with_timestamp(mut self, timestamp: impl Into<String>) -> Options {
        self.timestamp = timestamp.into();
        self
    }
}

/// A piece of a stair that is made of several: what a [`Free`] stair is given with
/// [`Free::with_members`] so that the writer makes one `IfcStair` of them (`IfcRelAggregates`),
/// not one stair for each piece. Places are in the stair's own frame: relative to its origin.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Member<'a, 'b> {
    /// A flight: an evaluated object (a straight flight, a flat stretch) at a place. Its
    /// solids become one `IfcStairFlight`; parts named `…rail…` join the stair's handrail and
    /// parts named `Landing…` become landings.
    Flight {
        /// The evaluated object.
        object: &'b Evaluated<'a>,
        /// Where its origin stands, in metres.
        at: [f64; 2],
        /// Turn about the vertical, in degrees, counter-clockwise.
        rotation: f64,
        /// Height of its z = 0, in metres.
        height: f64,
    },
    /// A flat landing, or any other plain solid of the stair: an `IfcSlab` (`LANDING`).
    Landing {
        /// The solids, in the stair's frame.
        solids: Vec<Body>,
        /// Its name; `Landing n` when empty.
        name: Option<String>,
    },
}

/// An object that stands on its own, not in a wall: a slab, column, beam, stair, railing,
/// curtain wall… Its model is placed on the storey at a point, turned about the vertical.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Free<'a, 'b> {
    /// The evaluated object (its slots hold its drawn geometry, in its own coordinates).
    pub object: &'b Evaluated<'a>,
    /// Where the object's origin stands on the storey, in metres.
    pub at: [f64; 2],
    /// Turn about the vertical axis through `at`, in degrees, counter-clockwise.
    pub rotation: f64,
    /// Height of the object's z = 0 above the storey, in metres.
    pub height: f64,
    /// The storey it stands on: a place in [`Options::storeys`] (0 when there is only one).
    pub storey: usize,
    /// Its name, description and tag.
    pub info: Info,
    /// A placement in 3D, applied to the object's own coordinates before `rotation`, `at` and
    /// `height`: an affine map as three rows `[a, b, c, t]` (a point `p` goes to `a·p + t`, one
    /// row for each coordinate). Use it to tilt the object (a sloped beam) or to mirror it (a
    /// determinant below zero: the solids keep facing outwards). `None`: the object is only
    /// turned about the vertical.
    pub transform: Option<[[f64; 4]; 3]>,
    /// More pieces of the same stair ([`Member`]s): with any, the object is written as one
    /// `IfcStair` whose flights and landings are these pieces and its own parts.
    pub members: Vec<Member<'a, 'b>>,
}

impl<'a, 'b> Free<'a, 'b> {
    /// An object with its origin at a point on the storey, not turned, at the storey's level.
    pub fn new(object: &'b Evaluated<'a>, at: [f64; 2]) -> Free<'a, 'b> {
        Free {
            object,
            at,
            rotation: 0.0,
            height: 0.0,
            storey: 0,
            info: Info::default(),
            transform: None,
            members: Vec::new(),
        }
    }

    /// The same stair with more pieces: flights (other evaluated objects at their places) and
    /// flat landings (plain solids), written as flights and landings of this one `IfcStair`
    /// with `IfcRelAggregates`. The object itself keeps its own parts, named as for a decomposition.
    pub fn with_members(mut self, members: Vec<Member<'a, 'b>>) -> Free<'a, 'b> {
        self.members = members;
        self
    }

    /// The same object turned about the vertical, in degrees, counter-clockwise.
    pub fn with_rotation(mut self, degrees: f64) -> Free<'a, 'b> {
        self.rotation = degrees;
        self
    }

    /// The same object with its z = 0 at a height above the storey, in metres.
    pub fn with_height(mut self, height: f64) -> Free<'a, 'b> {
        self.height = height;
        self
    }

    /// The same object on another storey (a place in [`Options::storeys`]).
    pub fn with_storey(mut self, storey: usize) -> Free<'a, 'b> {
        self.storey = storey;
        self
    }

    /// The same object with a name, description and tag.
    pub fn with_info(mut self, info: Info) -> Free<'a, 'b> {
        self.info = info;
        self
    }

    /// The same object with a placement in 3D (see [`Free::transform`]).
    pub fn with_transform(mut self, rows: [[f64; 4]; 3]) -> Free<'a, 'b> {
        self.transform = Some(rows);
        self
    }
}

/// An object placed in a slab, covering or roof that is itself a [`Free`] object (proposal
/// 0048): a ceiling light, a diffuser or a sprinkler in a ceiling. It stands in the host's own
/// coordinates and was evaluated with the values the host provides
/// ([`Evaluated::provides`]). The file holds the host whole, an `IfcOpeningElement` for the
/// void the object declares (`IfcRelVoidsElement` to the host, `IfcRelFillsElement` to the
/// object), and the object on the storey of its host. An object that declares no void is just
/// written. The quantities of the host are net of the void.
#[derive(Debug, Clone)]
pub struct AreaHosted<'a, 'b> {
    /// The evaluated object.
    pub object: &'b Evaluated<'a>,
    /// The host: its place in the `free` list. It must have no [`Free::transform`].
    pub host: usize,
    /// Where the object's origin lies, in the host's own plan coordinates, in metres.
    pub at: [f64; 2],
    /// Turn about the vertical axis, in degrees, counter-clockwise.
    pub angle: f64,
    /// How far the object's origin is above the host's own z = 0, in metres.
    pub elevation: f64,
    /// Its name, description and tag.
    pub info: Info,
    /// For an object in a face of a pitched roof (proposal 0061): where the face puts it.
    pub frame: Option<opo_engine::RoofFrame>,
}

impl<'a, 'b> AreaHosted<'a, 'b> {
    /// An object in the host `host` of the free objects, at a point, not turned, with the
    /// default name.
    pub fn new(object: &'b Evaluated<'a>, host: usize, at: [f64; 2]) -> AreaHosted<'a, 'b> {
        AreaHosted {
            object,
            host,
            at,
            angle: 0.0,
            elevation: 0.0,
            info: Info::default(),
            frame: None,
        }
    }

    /// The same object, in a face of a pitched roof (proposal 0061).
    #[must_use]
    pub fn in_roof(mut self, frame: opo_engine::RoofFrame) -> Self {
        self.frame = Some(frame);
        self
    }
}

/// A room: a space of the storey, written as an `IfcSpace` with the outline of its floor
/// (and the holes in it: columns, shafts), its height, its type and its quantities.
///
/// Points are metres on the storey, in the order round the outline (either direction).
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Room {
    /// The outline of the floor.
    pub outline: Vec<[f64; 2]>,
    /// Holes in the floor, each an outline.
    pub holes: Vec<Vec<[f64; 2]>>,
    /// Height of the room above its floor, in metres.
    pub height: f64,
    /// Height of the floor above the storey, in metres.
    pub elevation: f64,
    /// The storey it belongs to: a place in [`Options::storeys`] (0 when there is only one).
    pub storey: usize,
    /// The room's type (`IfcSpaceTypeEnum`: `INTERNAL`, `EXTERNAL`, `PARKING`, `SPACE`,
    /// `GFA`, `NOTDEFINED`…). `None`: `NOTDEFINED`.
    pub predefined_type: Option<String>,
    /// Its long name (what the room is called on a plan: "Living room"). `None`: none.
    pub long_name: Option<String>,
    /// Its name (the number on a plan), description and the application's key and properties.
    pub info: Info,
}

impl Room {
    /// A room with the outline of its floor and its height, in metres; no holes, on the first
    /// storey with its floor at the storey's level.
    pub fn new(outline: Vec<[f64; 2]>, height: f64) -> Room {
        Room {
            outline,
            height,
            ..Room::default()
        }
    }

    /// The same room with holes in its floor, each an outline.
    pub fn with_holes(mut self, holes: Vec<Vec<[f64; 2]>>) -> Room {
        self.holes = holes;
        self
    }

    /// The same room with its floor at a height above the storey, in metres.
    pub fn with_elevation(mut self, elevation: f64) -> Room {
        self.elevation = elevation;
        self
    }

    /// The same room on another storey (a place in [`Options::storeys`]).
    pub fn with_storey(mut self, storey: usize) -> Room {
        self.storey = storey;
        self
    }

    /// The same room with its type (`IfcSpaceTypeEnum`, see [`Room::predefined_type`]).
    pub fn with_predefined_type(mut self, predefined_type: impl Into<String>) -> Room {
        self.predefined_type = Some(predefined_type.into());
        self
    }

    /// The same room with its long name.
    pub fn with_long_name(mut self, long_name: impl Into<String>) -> Room {
        self.long_name = Some(long_name.into());
        self
    }

    /// The same room with its name, description, key and properties.
    pub fn with_info(mut self, info: Info) -> Room {
        self.info = info;
        self
    }

    /// Area enclosed by a ring of points, in square metres.
    fn ring_area(ring: &[[f64; 2]]) -> f64 {
        let n = ring.len();
        (0..n)
            .map(|i| {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            / 2.0
    }

    fn ring_length(ring: &[[f64; 2]]) -> f64 {
        let n = ring.len();
        (0..n)
            .map(|i| {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
            })
            .sum()
    }
}

/// Write walls and the objects placed in them as an IFC 4.3 STEP file (see [`write_all`] for
/// objects that stand on their own too).
pub fn write(
    walls: &[&Evaluated<'_>],
    objects: &[Placement<'_, '_>],
    options: &Options,
) -> Result<String, Error> {
    let walls: Vec<Wall<'_, '_>> = walls.iter().map(|w| Wall::new(w)).collect();
    let objects: Vec<Hosted<'_, '_>> = objects.iter().map(|p| Hosted::new(*p)).collect();
    write_all(&walls, &objects, &[], options)
}

/// Write walls, the objects placed in them and the objects that stand on their own as an
/// IFC 4.3 STEP file. Free objects are written after the hosted ones, in the order given.
///
/// Walls are joined per storey, so walls of different storeys never join. A [`Placement`]
/// names its wall by its place in `walls`.
pub fn write_all(
    walls: &[Wall<'_, '_>],
    objects: &[Hosted<'_, '_>],
    free: &[Free<'_, '_>],
    options: &Options,
) -> Result<String, Error> {
    write_scene(walls, objects, free, &[], options)
}

/// [`write_all`] with rooms: each is an `IfcSpace` of its storey, below the storey (an
/// aggregation, as IFC has it), with its floor outline extruded to its height and the quantities
/// of `Qto_SpaceBaseQuantities` that the outline gives (`Height`, `GrossFloorArea`,
/// `NetFloorArea` (holes taken out), `GrossPerimeter`, `NetPerimeter`, `GrossVolume`,
/// `NetVolume`).
pub fn write_scene(
    walls: &[Wall<'_, '_>],
    objects: &[Hosted<'_, '_>],
    free: &[Free<'_, '_>],
    rooms: &[Room],
    options: &Options,
) -> Result<String, Error> {
    write_scene_with_areas(walls, objects, free, rooms, &[], options)
}

/// [`write_scene`] with objects placed in slabs, coverings or roofs of the free objects
/// (proposal 0048): see [`AreaHosted`]. They are written after the free objects.
pub fn write_scene_with_areas(
    walls: &[Wall<'_, '_>],
    objects: &[Hosted<'_, '_>],
    free: &[Free<'_, '_>],
    rooms: &[Room],
    areas: &[AreaHosted<'_, '_>],
    options: &Options,
) -> Result<String, Error> {
    let storeys: Vec<Storey> = if options.storeys.is_empty() {
        vec![Storey {
            name: options.storey.clone(),
            elevation: options.context.level_elevation,
        }]
    } else {
        options.storeys.clone()
    };
    let too_high = |what: &str, i: usize, storey: usize| {
        Error(format!(
            "{what} {i} stands on storey {storey}, but there are {} storeys",
            storeys.len()
        ))
    };
    for (i, wall) in walls.iter().enumerate() {
        if wall.storey >= storeys.len() {
            return Err(too_high("wall", i, wall.storey));
        }
        if wall.join_storey.is_some_and(|g| g >= storeys.len()) {
            return Err(too_high("wall", i, wall.join_storey.unwrap_or(0)));
        }
    }
    for (i, a) in areas.iter().enumerate() {
        match free.get(a.host) {
            None => {
                return Err(Error(format!(
                    "area object {i} names free object {}, which is not in the scene",
                    a.host
                )));
            }
            Some(f) if f.transform.is_some() => {
                return Err(Error(format!(
                    "area object {i} is in free object {}, which has a transform",
                    a.host
                )));
            }
            Some(_) => {}
        }
    }
    // The storey whose scene a wall is built and joined in.
    let group = |w: &Wall<'_, '_>| w.join_storey.unwrap_or(w.storey);
    for (i, f) in free.iter().enumerate() {
        if f.storey >= storeys.len() {
            return Err(too_high("free object", i, f.storey));
        }
    }
    for (i, r) in rooms.iter().enumerate() {
        if r.storey >= storeys.len() {
            return Err(too_high("room", i, r.storey));
        }
        if r.outline.len() < 3 || r.holes.iter().any(|h| h.len() < 3) {
            return Err(Error(format!("room {i} needs an outline of three points")));
        }
        if r.height <= 0.0 || !r.height.is_finite() || Room::ring_area(&r.outline).abs() < 1e-12 {
            return Err(Error(format!("room {i} has no height or no area")));
        }
    }
    let mut keys = std::collections::BTreeSet::new();
    let given = walls
        .iter()
        .map(|x| &x.info)
        .chain(objects.iter().map(|x| &x.info))
        .chain(free.iter().map(|x| &x.info))
        .chain(areas.iter().map(|x| &x.info))
        .chain(rooms.iter().map(|x| &x.info));
    for key in given.filter_map(|i| i.key.as_ref()) {
        if !keys.insert(key) {
            return Err(Error(format!("the key {key:?} is given to two elements")));
        }
    }
    // One scene per storey: its walls, and the objects in them, with their walls' places
    // in the storey's own list.
    let mut scenes = Vec::new();
    let mut wall_at = vec![(0, 0); walls.len()];
    let mut object_at = vec![(0, 0); objects.len()];
    for s in 0..storeys.len() {
        let mut here: Vec<&Evaluated<'_>> = Vec::new();
        for (i, wall) in walls.iter().enumerate().filter(|(_, x)| group(x) == s) {
            wall_at[i] = (s, here.len());
            here.push(wall.object);
        }
        let mut placed = Vec::new();
        for (i, h) in objects.iter().enumerate() {
            let p = &h.placement;
            let wall = walls.get(p.wall).ok_or_else(|| {
                Error(format!(
                    "an object names wall {}, which is not in the scene",
                    p.wall
                ))
            })?;
            if group(wall) == s {
                object_at[i] = (s, placed.len());
                let mut moved = h.placement;
                moved.wall = wall_at[p.wall].1;
                placed.push(moved);
            }
        }
        scenes.push(build_scene(&here, &placed, options.lod)?);
    }
    let mut w = Writer::new(&options.seed);
    w.ifc4 = options.schema == Schema::Ifc4;
    w.templates = options.templates.clone();

    // Project, units and contexts.
    let origin = w.add("IFCCARTESIANPOINT((0.,0.,0.))");
    let wcs = w.add(format!("IFCAXIS2PLACEMENT3D({origin},$,$)"));
    let model = w.add(format!(
        "IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,{wcs},$)"
    ));
    let body_ctx = w.add(format!(
        "IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,{model},$,.MODEL_VIEW.,$)"
    ));
    let units = [
        ".LENGTHUNIT.,$,.METRE.",
        ".AREAUNIT.,$,.SQUARE_METRE.",
        ".VOLUMEUNIT.,$,.CUBIC_METRE.",
        ".PLANEANGLEUNIT.,$,.RADIAN.",
        // The mass unit is the gram with a kilo prefix, written out so no reader guesses.
        ".MASSUNIT.,.KILO.,.GRAM.",
    ]
    .map(|u| w.add(format!("IFCSIUNIT(*,{u})")));
    let units = w.add(format!("IFCUNITASSIGNMENT(({}))", units.join(",")));
    w.units_line = w.lines.len() - 1;
    let gid = w.gid("project");
    let project = w.add(format!(
        "IFCPROJECT({gid},$,{},$,$,$,$,({model}),{units})",
        text(&options.project)
    ));
    w.project = Some((w.lines.len() - 1, model.clone()));

    // Site, building and storey.
    let site_pl = w.add(format!("IFCLOCALPLACEMENT($,{wcs})"));
    let gid = w.gid("site");
    let site = w.add(format!(
        "IFCSITE({gid},$,{},$,$,{site_pl},$,$,.ELEMENT.,$,$,$,$,$)",
        text(&options.site)
    ));
    let building_pl = w.add(format!("IFCLOCALPLACEMENT({site_pl},{wcs})"));
    let gid = w.gid("building");
    let building = w.add(format!(
        "IFCBUILDING({gid},$,{},$,$,{building_pl},$,$,.ELEMENT.,$,$,$)",
        text(&options.building)
    ));
    let mut storey_ids = Vec::new();
    for (k, st) in storeys.iter().enumerate() {
        let at = w.add(format!("IFCCARTESIANPOINT((0.,0.,{}))", real(st.elevation)));
        let axes = w.add(format!("IFCAXIS2PLACEMENT3D({at},$,$)"));
        let pl = w.add(format!("IFCLOCALPLACEMENT({building_pl},{axes})"));
        let gid = w.gid(&storey_path(k, ""));
        let id = w.add(format!(
            "IFCBUILDINGSTOREY({gid},$,{},$,$,{pl},$,$,.ELEMENT.,{})",
            text(&st.name),
            real(st.elevation)
        ));
        storey_ids.push((id, pl));
    }
    w.relate(
        "aggregates/project",
        "IFCRELAGGREGATES",
        &project,
        std::slice::from_ref(&site),
    );
    w.relate(
        "aggregates/site",
        "IFCRELAGGREGATES",
        &site,
        std::slice::from_ref(&building),
    );
    let all: Vec<String> = storey_ids.iter().map(|(id, _)| id.clone()).collect();
    w.relate("aggregates/building", "IFCRELAGGREGATES", &building, &all);

    let mut contained: Vec<Vec<String>> = vec![Vec::new(); storeys.len()];
    // Spaces are aggregated by their storey, not contained in it.
    let mut spaces: Vec<Vec<String>> = vec![Vec::new(); storeys.len()];
    // Every element with its evaluated object, for the type objects.
    let mut occurrences: Vec<(&Evaluated<'_>, String)> = Vec::new();

    // Placement axes of something built in the scene of storey `g` and put in storey `s`: the
    // scene's heights are measured from `g`, the file's from `s`.
    let elevations: Vec<f64> = storeys.iter().map(|x| x.elevation).collect();
    let shifted = |w: &mut Writer, g: usize, s: usize| -> String {
        if g == s {
            return wcs.clone();
        }
        let at = w.add(format!(
            "IFCCARTESIANPOINT((0.,0.,{}))",
            real(elevations[g] - elevations[s])
        ));
        w.add(format!("IFCAXIS2PLACEMENT3D({at},$,$)"))
    };
    // Walls, their own solids before openings are cut (the openings are their own elements).
    let mut wall_ids = Vec::new();
    for (i, wall) in walls.iter().enumerate() {
        let (g, j) = wall_at[i];
        let s = wall.storey;
        let (info, wall, sw) = (&wall.info, wall.object, &scenes[g].walls[j]);
        let storey_pl = &storey_ids[s].1;
        let wcs = &shifted(&mut w, g, s);
        let solid = match (&sw.listed, &sw.body) {
            // The list of added and subtracted solids (proposal 0047) is in the solid; the
            // openings are elements of their own.
            (Some(listed), _) => listed,
            (None, Body::Difference { from, .. }) => from.as_ref(),
            (None, b) => b,
        };
        let plan: Vec<PlanItem> = sw
            .layers
            .iter()
            .flat_map(|(profile, _)| outlines(profile))
            .collect();
        let shape = w.shape_with_plan(&body_ctx, std::slice::from_ref(solid), &plan)?;
        let pl = w.add(format!("IFCLOCALPLACEMENT({storey_pl},{wcs})"));
        let path = element_path("wall", i, info);
        let id = w.element(&path, wall, info, i, &pl, shape.as_deref())?;
        let gross = solid.volume();
        // A net volume the engine could not measure is left out, with everything derived from it.
        let measured = match sw.body.try_volume() {
            Ok(net) => Measured::of_wall(wall, sw, solid, gross, net.value),
            Err(_) => Measured {
                gross_volume: Some(gross),
                ..Measured::default()
            },
        };
        w.psets(&path, wall, info, &id, &measured)?;
        w.material(&path, wall, &id, &[])?;
        contained[s].push(id.clone());
        occurrences.push((wall, id.clone()));
        wall_ids.push((id, pl));
    }

    // Hosted objects, with the openings they cut and fill.
    for (i, h) in objects.iter().enumerate() {
        let (p, info) = (&h.placement, &h.info);
        let (g, k) = object_at[i];
        let s = walls[p.wall].storey;
        let so = &scenes[g].objects[k];
        let storey_pl = &storey_ids[s].1;
        let wcs = &shifted(&mut w, g, s);
        let (wall_id, _wall_pl) = wall_ids[p.wall].clone();
        let path = element_path("object", i, info);
        // An object that is itself an opening (a niche, a recess) is the opening element: it
        // voids the wall, is not in the storey and fills nothing.
        if p.object.object().definition().ifc.class == "IfcOpeningElement" {
            if let Some(void) = &so.void {
                let shape = w.shape(&body_ctx, std::slice::from_ref(void))?;
                let pl = w.add(format!("IFCLOCALPLACEMENT({storey_pl},{wcs})"));
                let id = w.element(&path, p.object, info, i, &pl, shape.as_deref())?;
                w.psets(
                    &path,
                    p.object,
                    info,
                    &id,
                    &Measured::of_parts(p.object, &so.parts),
                )?;
                occurrences.push((p.object, id.clone()));
                let gid = w.gid(&format!("{path}/voids"));
                w.add(format!("IFCRELVOIDSELEMENT({gid},$,$,$,{wall_id},{id})"));
                continue;
            }
        }
        // The leaves moved apart from the frame, when the application asked for it.
        let parts: Vec<Part> = so
            .parts
            .iter()
            .map(|part| {
                let is_leaf = part.part.as_deref().is_some_and(|n| {
                    let n = n.to_lowercase();
                    n.starts_with("leaf") || n.starts_with("sash")
                });
                let mut part = part.clone();
                if is_leaf && h.leaf_offset != 0.0 {
                    part.body = part
                        .body
                        .mapped(&|q: [f64; 3]| [q[0], q[1] + h.leaf_offset, q[2]]);
                }
                part
            })
            .collect();
        let bodies: Vec<Body> = parts.iter().map(|part| part.body.clone()).collect();
        let plan = symbol_items(&so.symbols);
        let shape = w.shape_with_plan(&body_ctx, &bodies, &plan)?;
        w.aspects(&body_ctx, shape.as_deref(), &parts);
        let pl = w.add(format!("IFCLOCALPLACEMENT({storey_pl},{wcs})"));
        let id = w.element(&path, p.object, info, i, &pl, shape.as_deref())?;
        w.psets(
            &path,
            p.object,
            info,
            &id,
            &Measured::of_parts(p.object, &parts),
        )?;
        w.material(&path, p.object, &id, &parts)?;
        if is_space(p.object) {
            spaces[s].push(id.clone());
        } else {
            contained[s].push(id.clone());
        }
        occurrences.push((p.object, id.clone()));
        if let Some(void) = &so.void {
            let opening_pl = w.add(format!("IFCLOCALPLACEMENT({storey_pl},{wcs})"));
            write_openings(
                &mut w,
                &body_ctx,
                &path,
                &wall_id,
                &id,
                void,
                &opening_pl,
                true,
            )?;
        }
        // An object in two walls is one element: the second wall gets an opening of its own
        // that nothing fills (proposal 0072).
        if let (Some(w2), Some(void2)) = (p.wall2, &so.void2) {
            let (wall2_id, _) = wall_ids[w2].clone();
            let opening_pl = w.add(format!("IFCLOCALPLACEMENT({storey_pl},{wcs})"));
            write_openings(
                &mut w,
                &body_ctx,
                &format!("{path}/wall2"),
                &wall2_id,
                &id,
                void2,
                &opening_pl,
                false,
            )?;
        }
    }

    // The hosts that hold objects: each one's scene, in its own coordinates, with the objects
    // placed (the engine cuts the host's solids; the file keeps them whole and writes the
    // cuts as openings).
    let mut area_scenes: Vec<Option<opo_engine::Scene>> = Vec::new();
    let mut area_at = vec![(0usize, 0usize); areas.len()];
    for (h, f) in free.iter().enumerate() {
        let mut placements = Vec::new();
        for (i, a) in areas.iter().enumerate().filter(|(_, a)| a.host == h) {
            area_at[i] = (h, placements.len());
            placements.push(match &a.frame {
                Some(frame) => opo_engine::AreaPlacement::in_roof(a.object, 0, frame.clone())
                    .with_angle(a.angle),
                None => opo_engine::AreaPlacement::new(a.object, 0, a.at)
                    .with_angle(a.angle)
                    .with_elevation(a.elevation),
            });
        }
        area_scenes.push(if placements.is_empty() {
            None
        } else {
            Some(
                opo_engine::build_scene_with(
                    &opo_engine::SceneInput::new(options.lod)
                        .with_others(&[f.object])
                        .with_area_objects(&placements),
                )
                .map_err(|e| Error(e.to_string()))?,
            )
        });
    }
    let mut free_ids: Vec<String> = Vec::new();

    // Objects that stand on their own: their model's solids, turned and moved in place.
    for (i, f) in free.iter().enumerate() {
        let (sin, cos) = f.rotation.to_radians().sin_cos();
        let place = |q: [f64; 3]| {
            let q = f.transform.map_or(q, |m| apply(&m, q));
            [
                f.at[0] + q[0] * cos - q[1] * sin,
                f.at[1] + q[0] * sin + q[1] * cos,
                q[2] + f.height,
            ]
        };
        let mut parts = f.object.model(options.lod)?;
        let own = parts.len();
        let bodies: Vec<Body> = parts.iter().map(|part| part.body.mapped(&place)).collect();
        let symbols: Vec<DrawingItem> = f
            .object
            .plan_symbols(options.lod)?
            .into_iter()
            .map(|mut d| {
                d.curves = d.curves.iter().map(|c| c.mapped(&place)).collect();
                d.area = d.area.map(|a| a.mapped(&place));
                d
            })
            .collect();
        // An object that names a decomposition has its parts below it: the element keeps the
        // plan, its parts the solids.
        let mut groups = decompose(f.object, &parts);
        if !f.members.is_empty() {
            add_members(f, options, &mut parts, own, &mut groups)?;
        }
        // Without plan symbols the plan shows the solids' outlines as the `FootPrint`.
        let mut plan = symbol_items(&symbols);
        if plan.is_empty() {
            plan = bodies.iter().flat_map(body_outlines).collect();
        }
        let shape = if groups.is_empty() {
            let shape = w.shape_with_plan(&body_ctx, &bodies, &plan)?;
            w.aspects(&body_ctx, shape.as_deref(), &parts);
            shape
        } else {
            w.shape_with_plan(&body_ctx, &[], &plan)?
        };
        let storey_pl = &storey_ids[f.storey].1;
        let pl = w.add(format!("IFCLOCALPLACEMENT({storey_pl},{wcs})"));
        let path = element_path("free", i, &f.info);
        let id = w.element(&path, f.object, &f.info, i, &pl, shape.as_deref())?;
        // What is measured is measured on the solids as they stand: a tilted extrusion is no
        // longer a vertical one.
        let mut measured = match &f.transform {
            Some(m) => {
                let mut stood = parts.clone();
                for p in &mut stood {
                    p.body = p.body.transformed(m);
                }
                Measured::of_parts(f.object, &stood)
            }
            None => Measured::of_parts(f.object, &parts),
        };
        // A host with objects in it: its net volume is what the voids leave. The net plan
        // area and net weight are then not known exactly, so they are not written.
        if let Some(scene) = &area_scenes[i] {
            if let Some(element) = scene.elements.first() {
                // Not measured: no NetVolume is written, rather than a bound given as a volume.
                let net = element.body.try_volume().map(|m| m.value).ok();
                if net.is_none() {
                    measured.net_volume = None;
                    measured.net_weight = None;
                    measured.net_footprint_area = None;
                    measured.overrides.push(("NetVolume", f64::NAN));
                }
                // The body of the scene element is its layers: a roof or slab with more
                // parts (a parapet, an upstand) has a gross volume that they add to. What the
                // openings took from the layers is taken from the gross volume.
                let layers_whole: f64 = f
                    .object
                    .layer_parts(options.lod)?
                    .iter()
                    .map(|p| p.body.volume())
                    .sum();
                let net = match (net, measured.gross_volume) {
                    (Some(n), Some(g)) if layers_whole > 0.0 => Some(g - (layers_whole - n)),
                    (n, _) => n,
                };
                if let Some(net) = net
                    && (measured.gross_volume.unwrap_or(net) - net).abs() > 1e-12
                {
                    measured.net_volume = Some(net);
                    measured.net_weight = None;
                    measured.net_footprint_area = None;
                    measured.overrides.push(("NetVolume", net));
                    // A hole through every layer takes plan area; a pocket does not. The
                    // plan area left is that of the layer that keeps most of it.
                    let plan = element
                        .layers
                        .iter()
                        .map(|l| l.footprint.area())
                        .fold(None, |m: Option<f64>, a| Some(m.map_or(a, |m| m.max(a))));
                    if let Some(plan) = plan {
                        measured.overrides.push(("NetArea", plan));
                    }
                }
            }
        }
        w.psets(&path, f.object, &f.info, &id, &measured)?;
        w.ports(&path, f.object, &id, &pl, &place);
        w.material(&path, f.object, &id, &parts)?;
        let mut below = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            let solids: Vec<Body> = group
                .parts
                .iter()
                .map(|k| parts[*k].body.mapped(&place))
                .collect();
            let shape = w.shape(&body_ctx, &solids)?;
            let part_id = w.part(&format!("{path}/part/{g}"), group, &pl, shape.as_deref());
            // The part's own materials and named solids, like any element's.
            let group_parts: Vec<Part> = group.parts.iter().map(|k| parts[*k].clone()).collect();
            w.aspects(&body_ctx, shape.as_deref(), &group_parts);
            w.material(
                &format!("{path}/part/{g}"),
                f.object,
                &part_id,
                &group_parts,
            )?;
            // A flight's volume: its parts together, where they share space counted once.
            // Only written where that is exact (straight edges only).
            if group.class == "IFCSTAIRFLIGHT" {
                let bodies: Vec<&Body> = group.parts.iter().map(|k| &parts[*k].body).collect();
                if let Some(v) = opo_recipe::convex::union_volume(&bodies) {
                    w.flight_quantities(&format!("{path}/part/{g}"), &part_id, v);
                }
            }
            below.push(part_id);
        }
        if !below.is_empty() {
            w.relate(&format!("{path}/parts"), "IFCRELAGGREGATES", &id, &below);
        }
        if is_space(f.object) {
            spaces[f.storey].push(id.clone());
        } else {
            contained[f.storey].push(id.clone());
        }
        occurrences.push((f.object, id.clone()));
        free_ids.push(id);
    }

    // Objects in slabs, coverings and roofs: the object, and the opening it cuts in its host.
    for (i, a) in areas.iter().enumerate() {
        let f = &free[a.host];
        let (sin, cos) = f.rotation.to_radians().sin_cos();
        let place = |q: [f64; 3]| {
            [
                f.at[0] + q[0] * cos - q[1] * sin,
                f.at[1] + q[0] * sin + q[1] * cos,
                q[2] + f.height,
            ]
        };
        let (h, k) = area_at[i];
        let so = &area_scenes[h]
            .as_ref()
            .ok_or_else(|| Error("an area object has no scene".into()))?
            .objects[k];
        let bodies: Vec<Body> = so
            .parts
            .iter()
            .map(|part| part.body.mapped(&place))
            .collect();
        let symbols: Vec<DrawingItem> = so
            .symbols
            .iter()
            .cloned()
            .map(|mut d| {
                d.curves = d.curves.iter().map(|c| c.mapped(&place)).collect();
                d.area = d.area.map(|x| x.mapped(&place));
                d
            })
            .collect();
        let mut plan = symbol_items(&symbols);
        if plan.is_empty() {
            plan = bodies.iter().flat_map(body_outlines).collect();
        }
        let shape = w.shape_with_plan(&body_ctx, &bodies, &plan)?;
        w.aspects(&body_ctx, shape.as_deref(), &so.parts);
        let storey_pl = &storey_ids[f.storey].1;
        let pl = w.add(format!("IFCLOCALPLACEMENT({storey_pl},{wcs})"));
        let path = element_path("area", i, &a.info);
        let id = w.element(&path, a.object, &a.info, i, &pl, shape.as_deref())?;
        w.psets(
            &path,
            a.object,
            &a.info,
            &id,
            &Measured::of_parts(a.object, &so.parts),
        )?;
        w.material(&path, a.object, &id, &so.parts)?;
        occurrences.push((a.object, id.clone()));
        // A door or window in a curtain wall (proposal 0059) is a part of it: the curtain wall
        // has no solid to open, so no opening is written.
        if f.object.object().definition().ifc.class == "IfcCurtainWall" {
            w.relate(
                &format!("{path}/in-curtain-wall"),
                "IFCRELAGGREGATES",
                &free_ids[a.host],
                std::slice::from_ref(&id),
            );
            continue;
        }
        contained[f.storey].push(id.clone());
        // A void that takes nothing from the host (the object is not in it, or beside it) is
        // no opening.
        let cuts_host = so.void.as_ref().is_some_and(|void| {
            let Some((vlo, vhi)) = opo_recipe::chord::bounds(void) else {
                return false;
            };
            host_bounds(f, options.lod).is_some_and(|(lo, hi)| {
                (0..3).all(|k| vhi[k].min(hi[k]) - vlo[k].max(lo[k]) > 1e-9)
            })
        });
        if let (true, Some(void)) = (cuts_host, &so.void) {
            let void = void.mapped(&place);
            // A window or rooflight fills its opening; a chimney or pipe that passes through
            // the roof only gets the opening (proposal 0061).
            let passes_through = a
                .object
                .object()
                .definition()
                .host
                .as_ref()
                .and_then(|h| h.extra.get("direction"))
                .and_then(|d| d.as_str())
                == Some("vertical");
            write_openings(
                &mut w,
                &body_ctx,
                &path,
                &free_ids[a.host],
                &id,
                &void,
                &pl,
                !passes_through,
            )?;
        }
    }

    // Rooms: spaces below their storey.
    for (i, r) in rooms.iter().enumerate() {
        let ring = |pts: &[[f64; 2]], flip: bool| {
            let mut p: Vec<[f64; 3]> = pts.iter().map(|q| [q[0], q[1], r.elevation]).collect();
            if flip {
                p.reverse();
            }
            Loop::polygon(&p)
        };
        // Counter-clockwise outline, clockwise holes.
        let ccw = Room::ring_area(&r.outline) > 0.0;
        let body = Body::Extrusion {
            outer: ring(&r.outline, !ccw),
            holes: r
                .holes
                .iter()
                .map(|h| ring(h, Room::ring_area(h) > 0.0))
                .collect(),
            direction: [0.0, 0.0, r.height],
        };
        let shape = w.shape(&body_ctx, std::slice::from_ref(&body))?;
        let storey_pl = &storey_ids[r.storey].1;
        let pl = w.add(format!("IFCLOCALPLACEMENT({storey_pl},{wcs})"));
        let path = element_path("room", i, &r.info);
        let gid = w.gid(&path);
        let optional = |v: &Option<String>| v.as_deref().map_or_else(|| "$".into(), text);
        let name = r
            .info
            .name
            .as_deref()
            .map_or_else(|| text(&format!("Room {}", i + 1)), text);
        let predefined = r
            .predefined_type
            .as_deref()
            .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
            .map_or_else(|| ".NOTDEFINED.".to_string(), |p| format!(".{p}."));
        let id = w.add(format!(
            "IFCSPACE({gid},$,{name},{},$,{pl},{},{},.ELEMENT.,{predefined},$)",
            optional(&r.info.description),
            shape.as_deref().unwrap_or("$"),
            optional(&r.long_name),
        ));
        let holes: f64 = r.holes.iter().map(|h| Room::ring_area(h).abs()).sum();
        let gross = Room::ring_area(&r.outline).abs();
        let net = gross - holes;
        let perimeter = Room::ring_length(&r.outline);
        let inner: f64 = r.holes.iter().map(|h| Room::ring_length(h)).sum();
        let quantities = [
            ("Height", r.height),
            ("GrossFloorArea", gross),
            ("NetFloorArea", net),
            ("GrossPerimeter", perimeter),
            ("NetPerimeter", perimeter + inner),
            ("GrossVolume", gross * r.height),
            ("NetVolume", net * r.height),
        ];
        let items: Vec<String> = quantities
            .iter()
            .map(|(n, x)| {
                let (class, v) = quantity_kind(n, *x);
                w.add(format!("{class}({},$,$,{v},$)", text(n)))
            })
            .collect();
        let gid = w.gid(&format!("{path}/qto"));
        let qto = w.add(format!(
            "IFCELEMENTQUANTITY({gid},$,'Qto_SpaceBaseQuantities',$,$,({}))",
            items.join(",")
        ));
        let gid = w.gid(&format!("{path}/qto/rel"));
        w.add(format!(
            "IFCRELDEFINESBYPROPERTIES({gid},$,$,$,({id}),{qto})"
        ));
        let mut sets: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for p in &r.info.properties {
            sets.entry(p.set.clone())
                .or_default()
                .insert(p.name.clone(), p.value.measure());
        }
        for (set, props) in sets {
            let values: Vec<String> = props
                .iter()
                .map(|(n, v)| w.add(format!("IFCPROPERTYSINGLEVALUE({},$,{v},$)", text(n))))
                .collect();
            let gid = w.gid(&format!("{path}/pset/{set}"));
            let pset = w.add(format!(
                "IFCPROPERTYSET({gid},$,{},$,({}))",
                text(&set),
                values.join(",")
            ));
            let gid = w.gid(&format!("{path}/pset/{set}/rel"));
            w.add(format!(
                "IFCRELDEFINESBYPROPERTIES({gid},$,$,$,({id}),{pset})"
            ));
        }
        spaces[r.storey].push(id);
    }
    for (k, ids) in spaces.iter().enumerate() {
        if !ids.is_empty() {
            w.relate(
                &storey_path(k, "/spaces"),
                "IFCRELAGGREGATES",
                &storey_ids[k].0,
                ids,
            );
        }
    }

    w.types(&project, &occurrences);
    for (k, ids) in contained.iter().enumerate() {
        if !ids.is_empty() {
            let gid = w.gid(&storey_path(k, "/contains"));
            w.add(format!(
                "IFCRELCONTAINEDINSPATIALSTRUCTURE({gid},$,$,$,({}),{})",
                ids.join(","),
                storey_ids[k].0
            ));
        }
    }
    Ok(w.finish(options))
}

/// Whether an object's IFC class is `IfcSpace`, which a storey aggregates.
fn is_space(ev: &Evaluated<'_>) -> bool {
    ev.object()
        .definition()
        .ifc
        .class
        .eq_ignore_ascii_case("IfcSpace")
}

/// The entities of a file, numbered from 1.
struct Writer {
    lines: Vec<String>,
    seed: String,
    /// The project's line and its model context, so the plan context can be added to it.
    project: Option<(usize, String)>,
    /// The plan context's subcontexts (annotation, footprint), once an element needs them.
    plan: Option<(String, String)>,
    /// `IfcMaterial`s made so far, by name, and layer sets, by their key.
    materials: BTreeMap<String, String>,
    layer_sets: BTreeMap<String, String>,
    /// The largest distance, in metres, between a screw-shaped part and its B-spline
    /// approximation in the file (proposal 0054); `None` when every part is exact.
    approximation: Option<f64>,
    /// The solids of the last `shape` call: index of the body, reference of its item.
    last_items: Vec<(usize, String)>,
    /// The kind of the last `Body` representation.
    last_kind: String,
    /// Whether the file is IFC 4, which lacks some classes and enumeration values of IFC 4.3.
    ifc4: bool,
    /// The IFC property templates for the instances' own properties.
    templates: Option<std::sync::Arc<PsetTemplates>>,
    /// Notes for the file's header description.
    notes: Vec<String>,
    /// Whether an entry needs the derived unit W/(m²K), and the line of the unit assignment.
    thermal: bool,
    units_line: usize,
}

impl Writer {
    fn new(seed: &str) -> Writer {
        Writer {
            lines: Vec::new(),
            seed: seed.into(),
            project: None,
            plan: None,
            materials: BTreeMap::new(),
            layer_sets: BTreeMap::new(),
            approximation: None,
            templates: None,
            notes: Vec::new(),
            thermal: false,
            units_line: 0,
            last_items: Vec::new(),
            last_kind: String::new(),
            ifc4: false,
        }
    }

    /// The shape aspects of an element whose solids belong to named parts: one aspect per
    /// part, named like its material constituent, with a representation of its own that lists
    /// the solids already in the element's `Body` (nothing is written twice). Needs the
    /// solids of the last `shape` call to stand one for one with `parts`.
    fn aspects(&mut self, ctx: &str, shape: Option<&str>, parts: &[Part]) {
        let Some(shape) = shape else { return };
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for (n, item) in self.last_items.clone() {
            let Some(part) = parts.get(n) else { return };
            let Some(key) = &part.material else { continue };
            let name = part.part.clone().unwrap_or_else(|| key.clone());
            match groups.iter_mut().find(|g| g.0 == name) {
                Some(g) => g.1.push(item),
                None => groups.push((name, vec![item])),
            }
        }
        if groups.len() < 2 {
            return;
        }
        let kind = self.last_kind.clone();
        for (name, refs) in groups {
            let rep = self.add(format!(
                "IFCSHAPEREPRESENTATION({ctx},'Body','{kind}',({}))",
                refs.join(",")
            ));
            self.add(format!(
                "IFCSHAPEASPECT(({rep}),{},$,.T.,{shape})",
                text(&name)
            ));
        }
    }

    /// The class, predefined type and user-defined type to write for an object: those of the
    /// object in IFC 4.3, and in IFC 4, which lacks `IfcKerb`, `IfcPavement`, `IfcSign` and the
    /// railing type `FENCE` and the geographic element type `VEGETATION`, the nearest IFC 4 form: a building element proxy (or a railing) of
    /// the user-defined type named like the 4.3 class or value.
    fn for_schema(
        &self,
        class: &str,
        predefined: &str,
        object_type: &str,
    ) -> (String, String, String) {
        let plain = (
            class.to_string(),
            predefined.to_string(),
            object_type.to_string(),
        );
        if !self.ifc4 {
            return plain;
        }
        let user = |c: &str, name: &str| {
            let given = if object_type == "$" {
                text(name)
            } else {
                object_type.to_string()
            };
            (c.to_string(), ".USERDEFINED.".to_string(), given)
        };
        match (class, predefined) {
            ("IFCKERB", _) => user("IFCBUILDINGELEMENTPROXY", "Kerb"),
            ("IFCPAVEMENT", _) => user("IFCBUILDINGELEMENTPROXY", "Pavement"),
            ("IFCSIGN", _) => user("IFCBUILDINGELEMENTPROXY", "Sign"),
            ("IFCRAILING", ".FENCE.") => user("IFCRAILING", "Fence"),
            ("IFCGEOGRAPHICELEMENT", ".VEGETATION.") => user(class, "Vegetation"),
            _ => plain,
        }
    }

    /// Add an entity; its reference (`#n`).
    fn add(&mut self, entity: impl Into<String>) -> String {
        self.lines.push(entity.into());
        format!("#{}", self.lines.len())
    }

    /// A quoted GlobalId for a path in the scene.
    fn gid(&self, path: &str) -> String {
        format!("'{}'", global_id(&self.seed, path))
    }

    /// A relation from one object to others (`IFCRELAGGREGATES`, …).
    fn relate(&mut self, path: &str, class: &str, from: &str, to: &[String]) {
        let gid = self.gid(path);
        self.add(format!("{class}({gid},$,$,$,{from},({}))", to.join(",")));
    }

    /// The product shape of solids and plan items, or `None` for neither.
    fn shape_with_plan(
        &mut self,
        ctx: &str,
        bodies: &[Body],
        plan: &[PlanItem],
    ) -> Result<Option<String>, Error> {
        let reps = self.plan_reps(plan);
        self.shape_and(ctx, bodies, reps)
    }

    /// The product shape of solids, or `None` for no solid.
    fn shape(&mut self, ctx: &str, bodies: &[Body]) -> Result<Option<String>, Error> {
        self.shape_and(ctx, bodies, Vec::new())
    }

    /// The plan context and its two subcontexts, made on first use and added to the project.
    fn plan_contexts(&mut self) -> (String, String) {
        if let Some(p) = &self.plan {
            return p.clone();
        }
        let o = self.add("IFCCARTESIANPOINT((0.,0.))");
        let axes = self.add(format!("IFCAXIS2PLACEMENT2D({o},$)"));
        let ctx = self.add(format!(
            "IFCGEOMETRICREPRESENTATIONCONTEXT($,'Plan',2,1.E-05,{axes},$)"
        ));
        let sub = |w: &mut Writer, id: &str| {
            w.add(format!(
                "IFCGEOMETRICREPRESENTATIONSUBCONTEXT('{id}','Plan',*,*,*,*,{ctx},$,.PLAN_VIEW.,$)"
            ))
        };
        let annotation = sub(self, "Annotation");
        let footprint = sub(self, "FootPrint");
        if let Some((line, model)) = self.project.clone() {
            self.lines[line] =
                self.lines[line].replace(&format!("({model})"), &format!("({model},{ctx})"));
        }
        self.plan = Some((annotation.clone(), footprint.clone()));
        (annotation, footprint)
    }

    /// The plan representations of items: curves as `Annotation` (`Annotation2D`), outlines
    /// of areas as `FootPrint` (`Curve2D`), both in the plan context.
    fn plan_reps(&mut self, items: &[PlanItem]) -> Vec<String> {
        if items.is_empty() {
            return Vec::new();
        }
        let (annotation, footprint) = self.plan_contexts();
        let local = |p: [f64; 3]| [p[0], p[1]];
        let (mut curves, mut outlines) = (Vec::new(), Vec::new());
        for item in items {
            match item {
                PlanItem::Curve(c) => curves.push(self.curve(c, &local)),
                PlanItem::Outline(l) => outlines.push(self.loop_curve(l, &local)),
            }
        }
        let mut reps = Vec::new();
        for (ctx, id, kind, refs) in [
            (annotation, "Annotation", "Annotation2D", curves),
            (footprint, "FootPrint", "Curve2D", outlines),
        ] {
            if !refs.is_empty() {
                reps.push(self.add(format!(
                    "IFCSHAPEREPRESENTATION({ctx},'{id}','{kind}',({}))",
                    refs.join(",")
                )));
            }
        }
        reps
    }

    /// The product shape of solids with other representations already made.
    fn shape_and(
        &mut self,
        ctx: &str,
        bodies: &[Body],
        mut reps: Vec<String>,
    ) -> Result<Option<String>, Error> {
        // Faces (proposal 0033) are written as one surface model, beside the solids.
        let mut faces = Vec::new();
        for b in bodies {
            collect_faces(b, &mut faces);
        }
        if !faces.is_empty() {
            let model = self.surface_model(&faces)?;
            reps.insert(
                0,
                self.add(format!(
                    "IFCSHAPEREPRESENTATION({ctx},'Body','SurfaceModel',({model}))"
                )),
            );
        }
        let mut items = Vec::new();
        let mut swept = true;
        let mut order = Vec::new();
        for (n, b) in bodies.iter().enumerate() {
            if let Some((item, kind)) = self.solid(b)? {
                swept &= kind == SolidKind::Swept;
                items.push((item, kind));
                order.push(n);
            }
        }
        self.last_items.clear();
        if items.is_empty() {
            if reps.is_empty() {
                return Ok(None);
            }
            return Ok(Some(self.add(format!(
                "IFCPRODUCTDEFINITIONSHAPE($,$,({}))",
                reps.join(",")
            ))));
        }
        // Booleans are wrapped as CSG solids when they stand beside extrusions, so every
        // item is a solid model.
        let (kind, refs): (&str, Vec<String>) = if swept {
            ("SweptSolid", items.into_iter().map(|(r, _)| r).collect())
        } else if items.len() == 1 {
            let kind = match items[0].1 {
                SolidKind::Brep => "AdvancedBrep",
                SolidKind::Faceted => "Brep",
                _ => "CSG",
            };
            (kind, items.into_iter().map(|(r, _)| r).collect())
        } else {
            let refs = items
                .into_iter()
                .map(|(r, k)| {
                    if k == SolidKind::Csg {
                        self.add(format!("IFCCSGSOLID({r})"))
                    } else {
                        r
                    }
                })
                .collect();
            ("SolidModel", refs)
        };
        self.last_items = order.into_iter().zip(refs.iter().cloned()).collect();
        self.last_kind = kind.to_string();
        let rep = self.add(format!(
            "IFCSHAPEREPRESENTATION({ctx},'Body','{kind}',({}))",
            refs.join(",")
        ));
        reps.insert(0, rep);
        Ok(Some(self.add(format!(
            "IFCPRODUCTDEFINITIONSHAPE($,$,({}))",
            reps.join(",")
        ))))
    }

    /// A solid: its reference and what kind it is; `None` for an empty union.
    fn solid(&mut self, b: &Body) -> Result<Option<(String, SolidKind)>, Error> {
        Ok(match b {
            Body::Extrusion {
                outer,
                holes,
                direction,
            } => match split_bridged(outer, holes) {
                None => Some((self.extrusion(outer, holes, *direction)?, SolidKind::Swept)),
                Some(pieces) => {
                    // An outline of pieces joined by a zero-width bridge: one extrusion per
                    // piece, joined by a union (OpenCascade reads the bridged loop as empty).
                    let mut acc: Option<String> = None;
                    for (o, h) in &pieces {
                        let r = self.extrusion(o, h, *direction)?;
                        acc = Some(match acc {
                            None => r,
                            Some(a) => self.add(format!("IFCBOOLEANRESULT(.UNION.,{a},{r})")),
                        });
                    }
                    acc.map(|a| (a, SolidKind::Csg))
                }
            },
            Body::Revolution {
                outer,
                holes,
                center,
                axis,
                angle,
                rise,
            } => {
                if rise.abs() > 1e-12 {
                    // IFC 4.3 has no solid for a screw motion (proposal 0015 §5): an
                    // advanced B-rep with B-spline faces, within a stated distance of it
                    // (proposal 0054).
                    if !holes.is_empty() {
                        return Err(Error(
                            "a screw-shaped part with holes has no IFC solid yet".into(),
                        ));
                    }
                    return Ok(Some((
                        self.screw_brep(outer, *center, *axis, *angle, *rise)?,
                        SolidKind::Brep,
                    )));
                }
                Some((
                    self.revolution(outer, holes, *center, *axis, *angle)?,
                    SolidKind::Swept,
                ))
            }
            Body::Loft { sections } => Some((self.loft_brep(sections)?, SolidKind::Brep)),
            Body::Polyhedron { faces } => {
                let faces: Vec<_> = faces
                    .iter()
                    .cloned()
                    .map(opo_engine::PolyFace::new)
                    .collect();
                Some((self.faceted_brep(&faces)?, SolidKind::Faceted))
            }
            Body::FlatSolid { faces } => Some((self.faceted_brep(faces)?, SolidKind::Faceted)),
            Body::SpiralStep { .. } => Some((self.spiral_step(b)?, SolidKind::Csg)),
            // A face is no solid: `shape_and` writes it as a surface model.
            Body::Face { .. } => None,
            Body::Union { of } => {
                let mut acc: Option<String> = None;
                let mut kind = SolidKind::Swept;
                for x in of {
                    if let Some((r, k)) = self.solid(x)? {
                        acc = Some(match acc {
                            None => {
                                kind = k;
                                r
                            }
                            Some(a) => {
                                kind = SolidKind::Csg;
                                self.add(format!("IFCBOOLEANRESULT(.UNION.,{a},{r})"))
                            }
                        });
                    }
                }
                acc.map(|a| (a, kind))
            }
            Body::Difference { from, minus } => {
                let Some((mut acc, mut kind)) = self.solid(from)? else {
                    return Ok(None);
                };
                // One cut with the union of all cutters, not a chain of cuts: a cutter that
                // touches the result of an earlier cut makes OpenCascade return the wall
                // uncut (a round pavilion wall read 9 m high instead of 7.4 m).
                let mut cutters: Option<String> = None;
                for x in minus {
                    if let Some((r, _)) = self.solid(x)? {
                        cutters = Some(match cutters {
                            None => r,
                            Some(c) => self.add(format!("IFCBOOLEANRESULT(.UNION.,{c},{r})")),
                        });
                    }
                }
                if let Some(c) = cutters {
                    acc = self.add(format!("IFCBOOLEANRESULT(.DIFFERENCE.,{acc},{c})"));
                    kind = SolidKind::Csg;
                }
                Some((acc, kind))
            }
            // A body added to OPO after this writer was made: say so, never leave it out.
            other => {
                return Err(Error(format!(
                    "the IFC writer does not know this kind of body yet: {other:?}"
                )));
            }
        })
    }

    /// Faces (proposal 0033) as an `IfcShellBasedSurfaceModel` of one `IfcOpenShell`: each is an
    /// `IfcAdvancedFace` on an `IfcPlane`, bounded by edge loops (lines as `IfcLine`, arcs as
    /// rational B-spline curves, so arcs stay arcs), holes as inner bounds. A face is
    /// single-sided; its outline turns counter-clockwise about the plane's normal.
    fn surface_model(&mut self, faces: &[(&Loop, &[Loop])]) -> Result<String, Error> {
        let mut out = Vec::new();
        for (outer, holes) in faces {
            let mut bounds = Vec::new();
            for (k, l) in std::iter::once(*outer).chain(holes.iter()).enumerate() {
                let mut oriented = Vec::new();
                for c in &l.0 {
                    let (a, b) = c.ends();
                    let (va, vb) = (self.point3(a), self.point3(b));
                    let (va, vb) = (
                        self.add(format!("IFCVERTEXPOINT({va})")),
                        self.add(format!("IFCVERTEXPOINT({vb})")),
                    );
                    let curve = if c.degree == 1 {
                        let d = sub(b, a);
                        let len = norm(d);
                        let origin = self.point3(a);
                        let dir = self.direction(scale(d, 1.0 / len));
                        let vector = self.add(format!("IFCVECTOR({dir},{})", real(len)));
                        self.add(format!("IFCLINE({origin},{vector})"))
                    } else {
                        let pts: Vec<String> = c.points.iter().map(|p| self.point3(*p)).collect();
                        let (mults, knots) = knot_runs(&c.knots);
                        let mults: Vec<String> = mults.iter().map(|m| m.to_string()).collect();
                        let knots: Vec<String> = knots.iter().map(|k| real(*k)).collect();
                        let head = format!(
                            "{},({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.",
                            c.degree,
                            pts.join(","),
                            mults.join(","),
                            knots.join(",")
                        );
                        if c.weights.iter().all(|w| (w - 1.0).abs() < 1e-15) {
                            self.add(format!("IFCBSPLINECURVEWITHKNOTS({head})"))
                        } else {
                            let weights: Vec<String> = c.weights.iter().map(|w| real(*w)).collect();
                            self.add(format!(
                                "IFCRATIONALBSPLINECURVEWITHKNOTS({head},({}))",
                                weights.join(",")
                            ))
                        }
                    };
                    let edge = self.add(format!("IFCEDGECURVE({va},{vb},{curve},.T.)"));
                    oriented.push(self.add(format!("IFCORIENTEDEDGE(*,*,{edge},.T.)")));
                }
                let edge_loop = self.add(format!("IFCEDGELOOP(({}))", oriented.join(",")));
                bounds.push(if k == 0 {
                    self.add(format!("IFCFACEOUTERBOUND({edge_loop},.T.)"))
                } else {
                    self.add(format!("IFCFACEBOUND({edge_loop},.T.)"))
                });
            }
            let pts: Vec<[f64; 3]> = outer.0.iter().flat_map(|c| c.points.clone()).collect();
            let n = unit(outer.vector_area()).ok_or_else(|| Error("a face has no plane".into()))?;
            let o = pts[0];
            let x = pts
                .iter()
                .find_map(|p| {
                    let e = sub(*p, o);
                    unit(sub(e, scale(n, dot(e, n))))
                })
                .ok_or_else(|| Error("a face is a point".into()))?;
            let at = self.point3(o);
            let zd = self.direction(n);
            let xd = self.direction(x);
            let axes = self.add(format!("IFCAXIS2PLACEMENT3D({at},{zd},{xd})"));
            let plane = self.add(format!("IFCPLANE({axes})"));
            out.push(self.add(format!(
                "IFCADVANCEDFACE(({}),{plane},.T.)",
                bounds.join(",")
            )));
        }
        let shell = self.add(format!("IFCOPENSHELL(({}))", out.join(",")));
        Ok(self.add(format!("IFCSHELLBASEDSURFACEMODEL(({shell}))")))
    }

    /// A spiral step (proposal 0063): the screw-shaped solid of a rectangle that follows the
    /// underside (as for any screw-shaped part, proposal 0054: smooth faces within a stated
    /// distance of the true helix), less the half-space above the flat top. The flat top is
    /// exact; no flat facets stand in for a curved face.
    fn spiral_step(&mut self, b: &Body) -> Result<String, Error> {
        let Body::SpiralStep {
            center,
            inner,
            outer,
            start,
            angle,
            top,
            bottom,
        } = b
        else {
            return Err(Error("not a spiral step".into()));
        };
        let rise = bottom[1] - bottom[0];
        let (u, ztop) = (
            [start.to_radians().cos(), start.to_radians().sin()],
            top + rise.abs() + 0.05,
        );
        let at = |r: f64, z: f64| [center[0] + r * u[0], center[1] + r * u[1], z];
        let profile = Loop::polygon(&[
            at(*inner, bottom[0]),
            at(*outer, bottom[0]),
            at(*outer, ztop),
            at(*inner, ztop),
        ]);
        let screw = Body::Revolution {
            outer: profile,
            holes: Vec::new(),
            center: [center[0], center[1], 0.0],
            axis: [0.0, 0.0, 1.0],
            angle: *angle,
            rise,
        };
        let Some((screw, _)) = self.solid(&screw)? else {
            return Err(Error("a spiral step has no screw solid".into()));
        };
        let origin = self.point3([center[0], center[1], *top]);
        let (zd, xd) = (
            self.direction([0.0, 0.0, 1.0]),
            self.direction([1.0, 0.0, 0.0]),
        );
        let axes = self.add(format!("IFCAXIS2PLACEMENT3D({origin},{zd},{xd})"));
        let plane = self.add(format!("IFCPLANE({axes})"));
        // The material of the half-space lies above the plane, the way its normal points.
        let above = self.add(format!("IFCHALFSPACESOLID({plane},.F.)"));
        Ok(self.add(format!("IFCBOOLEANRESULT(.DIFFERENCE.,{screw},{above})")))
    }

    /// A polyhedron (proposal 0060) as an `IfcFacetedBrep`: one `IfcFace` of one polyloop for
    /// each face, the points written once each.
    fn faceted_brep(&mut self, faces: &[opo_engine::PolyFace]) -> Result<String, Error> {
        // Each loop is one polyloop; the points are written once each and shared. A face with
        // holes is one `IfcFace` with an outer bound and one `IfcFaceBound` for each inner loop
        // (proposal 0060).
        let mut points: Vec<([f64; 3], String)> = Vec::new();
        let mut shell = Vec::new();
        for f in faces {
            let mut bounds = Vec::new();
            for (k, l) in f.loops().enumerate() {
                let mut refs = Vec::new();
                for &p in l {
                    let known = points.iter().find(|(q, _)| norm(sub(p, *q)) <= 1e-9);
                    let r = match known {
                        Some((_, r)) => r.clone(),
                        None => {
                            let r = self.point3(p);
                            points.push((p, r.clone()));
                            r
                        }
                    };
                    refs.push(r);
                }
                let poly = self.add(format!("IFCPOLYLOOP(({}))", refs.join(",")));
                let kind = if k == 0 {
                    "IFCFACEOUTERBOUND"
                } else {
                    "IFCFACEBOUND"
                };
                bounds.push(self.add(format!("{kind}({poly},.T.)")));
            }
            shell.push(self.add(format!("IFCFACE(({}))", bounds.join(","))));
        }
        let closed = self.add(format!("IFCCLOSEDSHELL(({}))", shell.join(",")));
        Ok(self.add(format!("IFCFACETEDBREP({closed})")))
    }

    /// A loft body (proposal 0027) as an `IfcAdvancedBrep`: flat faces on `IfcPlane`, twisted
    /// ruled faces as `IfcBSplineSurfaceWithKnots` of degree 1 x 1, edges as `IfcLine`s. A
    /// corner that lies on another face's edge splits that edge, and a face with no area is
    /// left out, so the shell is closed where the sections meet along a shared line.
    fn loft_brep(&mut self, sections: &[Vec<[f64; 3]>]) -> Result<String, Error> {
        use opo_engine::{LoftFace, loft_faces};
        const EPS: f64 = 1e-9;
        // The faces as loops of corners, and for a twisted one its four corners.
        struct F {
            loop_: Vec<[f64; 3]>,
            twisted: Option<[[f64; 3]; 4]>,
        }
        let mut faces = Vec::new();
        for f in loft_faces(sections) {
            let (corners, twisted): (Vec<[f64; 3]>, Option<[[f64; 3]; 4]>) = match f {
                LoftFace::Cap(r) => (r, None),
                LoftFace::Patch { corners, planar } => {
                    (corners.to_vec(), (!planar).then_some(corners))
                }
            };
            // Corners that repeat the one before (or the first) are dropped.
            let mut l: Vec<[f64; 3]> = Vec::new();
            for p in corners {
                if l.last().is_none_or(|q| norm(sub(p, *q)) > EPS) {
                    l.push(p);
                }
            }
            while l.len() > 1 && norm(sub(l[0], l[l.len() - 1])) <= EPS {
                l.pop();
            }
            if l.len() < 3 || norm(opo_engine::area_vector(&l)) < 1e-12 {
                continue;
            }
            faces.push(F { loop_: l, twisted });
        }
        // The distinct corners.
        let mut verts: Vec<[f64; 3]> = Vec::new();
        let at = |p: [f64; 3], verts: &mut Vec<[f64; 3]>| -> usize {
            verts
                .iter()
                .position(|q| norm(sub(p, *q)) <= EPS)
                .unwrap_or_else(|| {
                    verts.push(p);
                    verts.len() - 1
                })
        };
        let mut loops: Vec<Vec<usize>> = Vec::new();
        for f in &faces {
            let l = f.loop_.iter().map(|p| at(*p, &mut verts)).collect();
            loops.push(l);
        }
        // Split every edge at the corners that lie strictly inside it.
        for l in &mut loops {
            let mut out = Vec::new();
            for k in 0..l.len() {
                let (a, b) = (l[k], l[(k + 1) % l.len()]);
                out.push(a);
                let (pa, pb) = (verts[a], verts[b]);
                let d = sub(pb, pa);
                let len2 = dot(d, d);
                let mut inside: Vec<(f64, usize)> = verts
                    .iter()
                    .enumerate()
                    .filter_map(|(i, q)| {
                        if i == a || i == b {
                            return None;
                        }
                        let t = dot(sub(*q, pa), d) / len2;
                        let off = norm(sub(*q, add(pa, scale(d, t))));
                        (t > 0.0 && t < 1.0 && off <= EPS).then_some((t, i))
                    })
                    .collect();
                inside.sort_by(|x, y| x.0.total_cmp(&y.0));
                out.extend(inside.into_iter().map(|(_, i)| i));
            }
            *l = out;
        }
        // Points, vertices and edges, each made once.
        let vertex: Vec<String> = verts
            .clone()
            .into_iter()
            .map(|p| {
                let pt = self.point3(p);
                self.add(format!("IFCVERTEXPOINT({pt})"))
            })
            .collect();
        let mut edges: std::collections::BTreeMap<(usize, usize), String> =
            std::collections::BTreeMap::new();
        let mut shell = Vec::new();
        for (f, l) in faces.iter().zip(&loops) {
            let mut oriented = Vec::new();
            for k in 0..l.len() {
                let (a, b) = (l[k], l[(k + 1) % l.len()]);
                let key = (a.min(b), a.max(b));
                let edge = match edges.get(&key) {
                    Some(e) => e.clone(),
                    None => {
                        let (pa, pb) = (verts[key.0], verts[key.1]);
                        let d = sub(pb, pa);
                        let len = norm(d);
                        let origin = self.point3(pa);
                        let dir = self.direction(scale(d, 1.0 / len));
                        let vector = self.add(format!("IFCVECTOR({dir},{})", real(len)));
                        let line = self.add(format!("IFCLINE({origin},{vector})"));
                        let e = self.add(format!(
                            "IFCEDGECURVE({},{},{line},.T.)",
                            vertex[key.0], vertex[key.1]
                        ));
                        edges.insert(key, e.clone());
                        e
                    }
                };
                let forward = if a == key.0 { ".T." } else { ".F." };
                oriented.push(self.add(format!("IFCORIENTEDEDGE(*,*,{edge},{forward})")));
            }
            let edge_loop = self.add(format!("IFCEDGELOOP(({}))", oriented.join(",")));
            let bound = self.add(format!("IFCFACEOUTERBOUND({edge_loop},.T.)"));
            let surface = match f.twisted {
                Some([p00, p10, p11, p01]) => {
                    // Control points by (u along the section, v along the loft).
                    let q: Vec<String> = [p00, p01, p10, p11]
                        .into_iter()
                        .map(|p| self.point3(p))
                        .collect();
                    self.add(format!(
                        "IFCBSPLINESURFACEWITHKNOTS(1,1,(({},{}),({},{})),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)",
                        q[0], q[1], q[2], q[3]
                    ))
                }
                None => {
                    let n = unit(opo_engine::area_vector(&f.loop_))
                        .ok_or_else(|| Error("a loft face has no plane".into()))?;
                    let o = f.loop_[0];
                    let x = f
                        .loop_
                        .iter()
                        .find_map(|p| {
                            let e = sub(*p, o);
                            unit(sub(e, scale(n, dot(e, n))))
                        })
                        .ok_or_else(|| Error("a loft face is a point".into()))?;
                    let at = self.point3(o);
                    let zd = self.direction(n);
                    let xd = self.direction(x);
                    let axes = self.add(format!("IFCAXIS2PLACEMENT3D({at},{zd},{xd})"));
                    self.add(format!("IFCPLANE({axes})"))
                }
            };
            shell.push(self.add(format!("IFCADVANCEDFACE(({bound}),{surface},.T.)")));
        }
        let closed = self.add(format!("IFCCLOSEDSHELL(({}))", shell.join(",")));
        Ok(self.add(format!("IFCADVANCEDBREP({closed})")))
    }

    /// A screw-shaped solid (a flat area turned about an axis and moved along it in proportion,
    /// proposal 0015) as an `IfcAdvancedBrep`: each edge of the profile sweeps a B-spline
    /// surface (the profile's own degree one way, a cubic the other), and the two ends are
    /// planar caps. IFC has no exact helix, so each path is a chain of cubic Béziers of at most
    /// 15 degrees; the largest distance from the true helix is kept in
    /// `approximation` and written in the file's header (proposal 0054).
    fn screw_brep(
        &mut self,
        outer: &Loop,
        center: [f64; 3],
        axis: [f64; 3],
        angle: f64,
        rise: f64,
    ) -> Result<String, Error> {
        let theta = angle.to_radians();
        let k = unit(axis).ok_or_else(|| Error("a screw part has no axis".into()))?;
        let spans = ((theta.abs() / 15f64.to_radians()) - 1e-9).ceil().max(1.0) as usize;
        let step = theta / spans as f64;
        let rate = rise / theta;
        // The point at turn `phi` and its derivative with respect to `phi`.
        let at = |p: [f64; 3], phi: f64| -> ([f64; 3], [f64; 3]) {
            let v = sub(p, center);
            let par = scale(k, dot(v, k));
            let perp = sub(v, par);
            let q = cross(k, perp);
            let pos = add(
                add(center, par),
                add(
                    add(scale(perp, phi.cos()), scale(q, phi.sin())),
                    scale(k, rate * phi),
                ),
            );
            let d = add(
                add(scale(perp, -phi.sin()), scale(q, phi.cos())),
                scale(k, rate),
            );
            (pos, d)
        };
        // The Bézier control points of the path of one point, and the worst distance.
        let mut worst: f64 = 0.0;
        let mut path = |p: [f64; 3]| -> Vec<[f64; 3]> {
            let mut out = vec![at(p, 0.0).0];
            for j in 0..spans {
                let (p0, d0) = at(p, step * j as f64);
                let (p1, d1) = at(p, step * (j + 1) as f64);
                let h = step / 3.0;
                let (c0, c1) = (add(p0, scale(d0, h)), sub(p1, scale(d1, h)));
                out.extend([c0, c1, p1]);
                for t in [0.25, 0.5, 0.75] {
                    let b = |a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| {
                        let u = 1.0 - t;
                        [0, 1, 2].map(|i| {
                            u * u * u * a[i]
                                + 3.0 * u * u * t * b[i]
                                + 3.0 * u * t * t * c[i]
                                + t * t * t * d[i]
                        })
                    };
                    let approx = b(p0, c0, c1, p1);
                    let exact = at(p, step * (j as f64 + t)).0;
                    worst = worst.max(norm(sub(approx, exact)));
                }
            }
            out
        };
        // The profile's edges, one per span of each curve (a circle is four arcs), so that a
        // closed edge never has to be one face's seam.
        let mut pieces: Vec<NurbsCurve> = Vec::new();
        for c in &outer.0 {
            let d = c.degree;
            if d == 0 || c.points.len() < d + 1 || (c.points.len() - 1) % d != 0 {
                return Err(Error(
                    "a screw part's profile has a curve of unknown shape".into(),
                ));
            }
            for i in 0..(c.points.len() - 1) / d {
                let (a, b) = (c.knots[(i + 1) * d], c.knots[(i + 1) * d + 1]);
                let mut knots = vec![a; d + 1];
                knots.extend(vec![b; d + 1]);
                pieces.push(NurbsCurve {
                    degree: d,
                    knots,
                    points: c.points[i * d..=(i + 1) * d].to_vec(),
                    weights: c.weights[i * d..=(i + 1) * d].to_vec(),
                });
            }
        }
        let curves = &pieces;
        let n = curves.len();
        if n < 2 {
            return Err(Error(
                "a screw part needs a profile of two edges or more".into(),
            ));
        }
        // Everything is in the profile's first position (turn 0) or its last (turn theta).
        let ends = |phi: f64, w: &mut Writer| -> Vec<String> {
            curves
                .iter()
                .map(|c| {
                    let p = at(c.ends().0, phi).0;
                    let pt = w.point3(p);
                    w.add(format!("IFCVERTEXPOINT({pt})"))
                })
                .collect()
        };
        let v0 = ends(0.0, self);
        let v1 = ends(theta, self);
        // The cubic path of each corner, as an edge from its first position to its last.
        let (mut mults, mut knots) = (vec![4usize], vec![0.0]);
        for j in 1..spans {
            mults.push(3);
            knots.push(j as f64);
        }
        mults.push(4);
        knots.push(spans as f64);
        let mults_s: Vec<String> = mults.iter().map(|m| m.to_string()).collect();
        let knots_s: Vec<String> = knots.iter().map(|x| real(*x)).collect();
        let mut helix_edges = Vec::new();
        let mut helix_points: Vec<Vec<[f64; 3]>> = Vec::new();
        for (c, (a, b)) in curves.iter().zip(v0.iter().zip(&v1)) {
            let pts = path(c.ends().0);
            let list: Vec<String> = pts.iter().map(|p| self.point3(*p)).collect();
            let curve = self.add(format!(
                "IFCBSPLINECURVEWITHKNOTS(3,({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)",
                list.join(","),
                mults_s.join(","),
                knots_s.join(",")
            ));
            helix_edges.push(self.add(format!("IFCEDGECURVE({a},{b},{curve},.T.)")));
            helix_points.push(pts);
        }
        // The profile's edges at both ends.
        let mut profile_edges: [Vec<String>; 2] = [Vec::new(), Vec::new()];
        for (end, phi) in [0.0, theta].into_iter().enumerate() {
            let v = if end == 0 { &v0 } else { &v1 };
            for (i, c) in curves.iter().enumerate() {
                let pts: Vec<[f64; 3]> = c.points.iter().map(|p| at(*p, phi).0).collect();
                let curve = self.nurbs_curve(c, &pts);
                profile_edges[end].push(self.add(format!(
                    "IFCEDGECURVE({},{},{curve},.T.)",
                    v[i],
                    v[(i + 1) % n]
                )));
            }
        }
        // Which way the profile moves, against its own normal.
        let area = outer.vector_area();
        let centroid = {
            let all: Vec<[f64; 3]> = curves.iter().flat_map(|c| c.points.clone()).collect();
            scale(
                all.iter().fold([0.0; 3], |s, p| add(s, *p)),
                1.0 / all.len() as f64,
            )
        };
        let motion = at(centroid, 0.0).1;
        let forward = dot(area, scale(motion, theta.signum())) > 0.0;
        let mut shell = Vec::new();
        // The side faces.
        for i in 0..n {
            let c = &curves[i];
            let (e0, e1) = (&profile_edges[0][i], &profile_edges[1][i]);
            let (h_a, h_b) = (&helix_edges[i], &helix_edges[(i + 1) % n]);
            let oriented = [
                self.add(format!("IFCORIENTEDEDGE(*,*,{e0},.T.)")),
                self.add(format!("IFCORIENTEDEDGE(*,*,{h_b},.T.)")),
                self.add(format!("IFCORIENTEDEDGE(*,*,{e1},.F.)")),
                self.add(format!("IFCORIENTEDEDGE(*,*,{h_a},.F.)")),
            ];
            let edge_loop = self.add(format!("IFCEDGELOOP(({}))", oriented.join(",")));
            let bound = self.add(format!("IFCFACEOUTERBOUND({edge_loop},.T.)"));
            // The surface: the edge's control points, each carried along its cubic path.
            let rows: Vec<String> = c
                .points
                .iter()
                .map(|p| {
                    let pts = path(*p);
                    let l: Vec<String> = pts.iter().map(|q| self.point3(*q)).collect();
                    format!("({})", l.join(","))
                })
                .collect();
            let (um, uk) = knot_runs(&c.knots);
            let um: Vec<String> = um.iter().map(|m| m.to_string()).collect();
            let uk: Vec<String> = uk.iter().map(|x| real(*x)).collect();
            let head = format!(
                "{},3,({}),.UNSPECIFIED.,.F.,.F.,.F.,({}),({}),({}),({}),.UNSPECIFIED.",
                c.degree,
                rows.join(","),
                um.join(","),
                mults_s.join(","),
                uk.join(","),
                knots_s.join(",")
            );
            let surface = if c.weights.iter().all(|w| (w - 1.0).abs() < 1e-15) {
                self.add(format!("IFCBSPLINESURFACEWITHKNOTS({head})"))
            } else {
                let w: Vec<String> = c
                    .weights
                    .iter()
                    .map(|w| {
                        let row = vec![real(*w); 3 * spans + 1];
                        format!("({})", row.join(","))
                    })
                    .collect();
                self.add(format!(
                    "IFCRATIONALBSPLINESURFACEWITHKNOTS({head},({}))",
                    w.join(",")
                ))
            };
            let sense = if forward { ".T." } else { ".F." };
            shell.push(self.add(format!("IFCADVANCEDFACE(({bound}),{surface},{sense})")));
        }
        // The caps: outward normals along and against the motion; the outline runs counter-
        // clockwise about the normal.
        for (end, edges) in profile_edges.iter().enumerate() {
            let phi = if end == 0 { 0.0 } else { theta };
            // The profile's normal at this end.
            let a = {
                let o = at(add(center, area), phi).0;
                sub(o, at(center, phi).0)
            };
            // Rotation keeps lengths, so `a` is the area vector turned with the profile.
            let normal_up = (end == 1) == forward;
            let nrm = unit(if normal_up { a } else { scale(a, -1.0) })
                .ok_or_else(|| Error("a screw part's profile has no plane".into()))?;
            // The profile is counter-clockwise about its own normal `a`.
            let same = normal_up;
            let mut oriented = Vec::new();
            if same {
                for e in edges {
                    oriented.push(self.add(format!("IFCORIENTEDEDGE(*,*,{e},.T.)")));
                }
            } else {
                for e in edges.iter().rev() {
                    oriented.push(self.add(format!("IFCORIENTEDEDGE(*,*,{e},.F.)")));
                }
            }
            let edge_loop = self.add(format!("IFCEDGELOOP(({}))", oriented.join(",")));
            let bound = self.add(format!("IFCFACEOUTERBOUND({edge_loop},.T.)"));
            let o = at(curves[0].ends().0, phi).0;
            let first = at(curves[0].ends().1, phi).0;
            let x = unit(sub(sub(first, o), scale(nrm, dot(sub(first, o), nrm))))
                .ok_or_else(|| Error("a screw part's profile edge is a point".into()))?;
            let at_o = self.point3(o);
            let zd = self.direction(nrm);
            let xd = self.direction(x);
            let axes = self.add(format!("IFCAXIS2PLACEMENT3D({at_o},{zd},{xd})"));
            let plane = self.add(format!("IFCPLANE({axes})"));
            shell.push(self.add(format!("IFCADVANCEDFACE(({bound}),{plane},.T.)")));
        }
        let _ = helix_points;
        self.approximation = Some(self.approximation.unwrap_or(0.0).max(worst));
        let closed = self.add(format!("IFCCLOSEDSHELL(({}))", shell.join(",")));
        Ok(self.add(format!("IFCADVANCEDBREP({closed})")))
    }

    /// A NURBS curve of the file, from its (moved) control points.
    fn nurbs_curve(&mut self, c: &NurbsCurve, pts: &[[f64; 3]]) -> String {
        if c.degree == 1 {
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            let d = sub(b, a);
            let len = norm(d);
            let origin = self.point3(a);
            let dir = self.direction(scale(d, 1.0 / len));
            let vector = self.add(format!("IFCVECTOR({dir},{})", real(len)));
            return self.add(format!("IFCLINE({origin},{vector})"));
        }
        let list: Vec<String> = pts.iter().map(|p| self.point3(*p)).collect();
        let (mults, knots) = knot_runs(&c.knots);
        let mults: Vec<String> = mults.iter().map(|m| m.to_string()).collect();
        let knots: Vec<String> = knots.iter().map(|k| real(*k)).collect();
        let head = format!(
            "{},({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.",
            c.degree,
            list.join(","),
            mults.join(","),
            knots.join(",")
        );
        if c.weights.iter().all(|w| (w - 1.0).abs() < 1e-15) {
            self.add(format!("IFCBSPLINECURVEWITHKNOTS({head})"))
        } else {
            let weights: Vec<String> = c.weights.iter().map(|w| real(*w)).collect();
            self.add(format!(
                "IFCRATIONALBSPLINECURVEWITHKNOTS({head},({}))",
                weights.join(",")
            ))
        }
    }

    /// An extruded area solid: the loops placed in their own plane, pulled along `direction`.
    fn extrusion(
        &mut self,
        outer: &Loop,
        holes: &[Loop],
        direction: [f64; 3],
    ) -> Result<String, Error> {
        let pts: Vec<[f64; 3]> = outer.0.iter().flat_map(|c| c.points.clone()).collect();
        let Some(&o) = pts.first() else {
            return Err(Error("an extrusion has an empty loop".into()));
        };
        // The loop's plane, from Newell's normal, turned towards the extrusion.
        let mut n = [0.0; 3];
        for k in 0..pts.len() {
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            n[0] += (a[1] - b[1]) * (a[2] + b[2]);
            n[1] += (a[2] - b[2]) * (a[0] + b[0]);
            n[2] += (a[0] - b[0]) * (a[1] + b[1]);
        }
        let mut z = unit(n).ok_or_else(|| Error("an extrusion's loop has no plane".into()))?;
        if dot(z, direction) < 0.0 {
            z = [-z[0], -z[1], -z[2]];
        }
        let depth = dot(direction, direction).sqrt();
        if dot(z, direction) <= 1e-9 * depth.max(1.0) {
            return Err(Error("an extrusion runs along its own plane".into()));
        }
        // x along the first edge that is not a point, in the plane.
        let x = pts
            .iter()
            .find_map(|p| {
                let e = sub(*p, o);
                unit(sub(e, scale(z, dot(e, z))))
            })
            .ok_or_else(|| Error("an extrusion's loop is a point".into()))?;
        let y = cross(z, x);
        let local = |p: [f64; 3]| {
            let e = sub(p, o);
            [dot(e, x), dot(e, y)]
        };
        let outer_curve = self.loop_curve(outer, &local);
        let profile = if holes.is_empty() {
            self.add(format!(
                "IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,{outer_curve})"
            ))
        } else {
            let inner: Vec<String> = holes.iter().map(|h| self.loop_curve(h, &local)).collect();
            self.add(format!(
                "IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,{outer_curve},({}))",
                inner.join(",")
            ))
        };
        let at = self.point3(o);
        let zd = self.direction(z);
        let xd = self.direction(x);
        let axes = self.add(format!("IFCAXIS2PLACEMENT3D({at},{zd},{xd})"));
        let along = self.direction([
            dot(direction, x) / depth,
            dot(direction, y) / depth,
            dot(direction, z) / depth,
        ]);
        Ok(self.add(format!(
            "IFCEXTRUDEDAREASOLID({profile},{axes},{along},{})",
            real(depth)
        )))
    }

    /// A revolved area solid: the loops placed in their own plane (which contains the axis),
    /// turned about the axis by `angle` degrees.
    fn revolution(
        &mut self,
        outer: &Loop,
        holes: &[Loop],
        center: [f64; 3],
        axis: [f64; 3],
        angle: f64,
    ) -> Result<String, Error> {
        let pts: Vec<[f64; 3]> = outer.0.iter().flat_map(|c| c.points.clone()).collect();
        let Some(&o) = pts.first() else {
            return Err(Error("a revolution has an empty loop".into()));
        };
        let mut n = [0.0; 3];
        for k in 0..pts.len() {
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            n[0] += (a[1] - b[1]) * (a[2] + b[2]);
            n[1] += (a[2] - b[2]) * (a[0] + b[0]);
            n[2] += (a[0] - b[0]) * (a[1] + b[1]);
        }
        let z = unit(n).ok_or_else(|| Error("a revolution's loop has no plane".into()))?;
        let x = pts
            .iter()
            .find_map(|p| {
                let e = sub(*p, o);
                unit(sub(e, scale(z, dot(e, z))))
            })
            .ok_or_else(|| Error("a revolution's loop is a point".into()))?;
        let y = cross(z, x);
        let local = |p: [f64; 3]| {
            let e = sub(p, o);
            [dot(e, x), dot(e, y)]
        };
        let outer_curve = self.loop_curve(outer, &local);
        let profile = if holes.is_empty() {
            self.add(format!(
                "IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,{outer_curve})"
            ))
        } else {
            let inner: Vec<String> = holes.iter().map(|h| self.loop_curve(h, &local)).collect();
            self.add(format!(
                "IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,{outer_curve},({}))",
                inner.join(",")
            ))
        };
        let at = self.point3(o);
        let zd = self.direction(z);
        let xd = self.direction(x);
        let axes = self.add(format!("IFCAXIS2PLACEMENT3D({at},{zd},{xd})"));
        // The axis in the profile's own coordinates (it lies in the plane).
        let c = local(center);
        let k = [dot(axis, x), dot(axis, y)];
        let loc = self.point3([c[0], c[1], 0.0]);
        let dir = self.direction([k[0], k[1], 0.0]);
        let ax = self.add(format!("IFCAXIS1PLACEMENT({loc},{dir})"));
        Ok(self.add(format!(
            "IFCREVOLVEDAREASOLID({profile},{axes},{ax},{})",
            real(angle.to_radians())
        )))
    }

    /// A closed curve in profile coordinates. Lines and circular arcs (every curve the
    /// engine makes) become one indexed poly curve, exact; any other NURBS curve makes the
    /// loop a composite curve of B-splines.
    fn loop_curve(&mut self, l: &Loop, local: &impl Fn([f64; 3]) -> [f64; 2]) -> String {
        if let Some((points, segments)) = indexed(l, local) {
            let list: Vec<String> = points
                .iter()
                .map(|p| format!("({},{})", real(p[0]), real(p[1])))
                .collect();
            let list = self.add(format!("IFCCARTESIANPOINTLIST2D(({}),$)", list.join(",")));
            let segments: Vec<String> = segments
                .iter()
                .map(|s| {
                    let i: Vec<String> = s.iter().map(|i| (i + 1).to_string()).collect();
                    match s.len() {
                        2 => format!("IFCLINEINDEX(({}))", i.join(",")),
                        _ => format!("IFCARCINDEX(({}))", i.join(",")),
                    }
                })
                .collect();
            return self.add(format!(
                "IFCINDEXEDPOLYCURVE({list},({}),.F.)",
                segments.join(",")
            ));
        }
        // Lines and quadratic curves only (a roof cell with conic ridges): one closed rational
        // B-spline, exact, because IfcOpenShell cannot read a composite curve with a B-spline
        // segment as a profile.
        if let Some(one) = self.merged_quadratic(l, local) {
            return one;
        }
        // A loop of one curve (an ellipse, a spline) is that curve: a composite of one segment
        // is valid, but some readers (IfcOpenShell) cannot read a profile made that way.
        if let [c] = l.0.as_slice() {
            return self.curve(c, local);
        }
        let segments: Vec<String> =
            l.0.iter()
                .map(|c| {
                    let curve = self.curve(c, local);
                    self.add(format!(
                        "IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,{curve})"
                    ))
                })
                .collect();
        self.add(format!("IFCCOMPOSITECURVE(({}),.F.)", segments.join(",")))
    }

    /// A loop of lines and quadratic NURBS curves (two or more) as one closed rational quadratic
    /// B-spline: every line becomes a quadratic (its middle point in the middle), the pieces
    /// share a control point at each joint, where the knot repeats twice (a corner is allowed).
    /// `None` for a loop with any other degree.
    fn merged_quadratic(
        &mut self,
        l: &Loop,
        local: &impl Fn([f64; 3]) -> [f64; 2],
    ) -> Option<String> {
        if l.0.len() < 2 || l.0.iter().any(|c| c.degree == 0 || c.degree > 2) {
            return None;
        }
        let mut pts: Vec<[f64; 2]> = Vec::new();
        let mut weights: Vec<f64> = Vec::new();
        let mut knots: Vec<f64> = Vec::new();
        for c in &l.0 {
            let (p, w, k): (Vec<[f64; 2]>, Vec<f64>, Vec<f64>) = if c.degree == 1 {
                if c.points.len() != 2 {
                    return None;
                }
                let (a, b) = (local(c.points[0]), local(c.points[1]));
                let (t0, t1) = (c.knots[0], c.knots[c.knots.len() - 1]);
                (
                    vec![a, [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], b],
                    vec![1.0; 3],
                    vec![t0, t0, t0, t1, t1, t1],
                )
            } else {
                (
                    c.points.iter().map(|q| local(*q)).collect(),
                    c.weights.clone(),
                    c.knots.clone(),
                )
            };
            if pts.is_empty() {
                pts = p;
                weights = w;
                knots = k;
            } else {
                // Shift the knots to continue where the last curve ended; the joint keeps two.
                let shift = knots[knots.len() - 1] - k[0];
                knots.pop();
                knots.extend(k[3..].iter().map(|t| t + shift));
                pts.extend(p.into_iter().skip(1));
                weights.extend(w.into_iter().skip(1));
            }
        }
        let (mults, values) = knot_runs(&knots);
        let cp: Vec<String> = pts.iter().map(|q| self.point2(*q)).collect();
        let mults: Vec<String> = mults.iter().map(|m| m.to_string()).collect();
        let values: Vec<String> = values.iter().map(|k| real(*k)).collect();
        let head = format!(
            "2,({}),.UNSPECIFIED.,.T.,.F.,({}),({}),.UNSPECIFIED.",
            cp.join(","),
            mults.join(","),
            values.join(",")
        );
        let weights: Vec<String> = weights.iter().map(|w| real(*w)).collect();
        Some(self.add(format!(
            "IFCRATIONALBSPLINECURVEWITHKNOTS({head},({}))",
            weights.join(",")
        )))
    }

    /// One NURBS curve in profile coordinates.
    fn curve(&mut self, c: &NurbsCurve, local: &impl Fn([f64; 3]) -> [f64; 2]) -> String {
        let pts: Vec<String> = c.points.iter().map(|p| self.point2(local(*p))).collect();
        if c.degree == 1 {
            return self.add(format!("IFCPOLYLINE(({}))", pts.join(",")));
        }
        let (mults, knots) = knot_runs(&c.knots);
        let mults: Vec<String> = mults.iter().map(|m| m.to_string()).collect();
        let knots: Vec<String> = knots.iter().map(|k| real(*k)).collect();
        let head = format!(
            "{},({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.",
            c.degree,
            pts.join(","),
            mults.join(","),
            knots.join(",")
        );
        if c.weights.iter().all(|w| (w - 1.0).abs() < 1e-15) {
            self.add(format!("IFCBSPLINECURVEWITHKNOTS({head})"))
        } else {
            let weights: Vec<String> = c.weights.iter().map(|w| real(*w)).collect();
            self.add(format!(
                "IFCRATIONALBSPLINECURVEWITHKNOTS({head},({}))",
                weights.join(",")
            ))
        }
    }

    fn point2(&mut self, p: [f64; 2]) -> String {
        self.add(format!(
            "IFCCARTESIANPOINT(({},{}))",
            real(p[0]),
            real(p[1])
        ))
    }

    fn point3(&mut self, p: [f64; 3]) -> String {
        self.add(format!(
            "IFCCARTESIANPOINT(({},{},{}))",
            real(p[0]),
            real(p[1]),
            real(p[2])
        ))
    }

    fn direction(&mut self, d: [f64; 3]) -> String {
        self.add(format!(
            "IFCDIRECTION(({},{},{}))",
            real(d[0]),
            real(d[1]),
            real(d[2])
        ))
    }

    /// An attribute-level property (`bsi::ifc::prop::<name>` in `opo::ifc.properties`) of the
    /// object as a STEP value: a length as a real, an enumeration as `.NAME.`; `$` when the
    /// object gives none or its value does not fit.
    fn attribute(&self, ev: &Evaluated<'_>, name: &str, kind: AttrKind) -> String {
        let key = format!("bsi::ifc::prop::{name}");
        let value = ev
            .object()
            .definition()
            .ifc
            .properties
            .iter()
            .flatten()
            .find(|(k, _)| **k == key)
            .and_then(|(_, e)| feel(ev, e));
        match (kind, value) {
            (AttrKind::Length, Some(v)) => v.as_f64().map_or("$".into(), real),
            (AttrKind::Enum, Some(Json::String(s)))
                if !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') =>
            {
                format!(".{s}.")
            }
            _ => "$".into(),
        }
    }

    /// A part of an element: an element of the group's class in the element's place, named
    /// by the group, with its predefined type.
    fn part(&mut self, path: &str, group: &Group, placement: &str, shape: Option<&str>) -> String {
        let gid = self.gid(path);
        let shape = shape.unwrap_or("$");
        let class = group.class;
        let predefined = format!(".{}.", group.predefined);
        // A stair flight has its number of risers and treads, riser height and tread length
        // first (not known here).
        let tail = if class == "IFCSTAIRFLIGHT" {
            format!("$,$,$,$,{predefined}")
        } else {
            predefined
        };
        self.add(format!(
            "{class}({gid},$,{},$,$,{placement},{shape},$,{tail})",
            text(&group.name)
        ))
    }

    /// `Qto_StairFlightBaseQuantities` of a flight: its gross and net volume (the solids are
    /// written uncut, so the two are the same).
    fn flight_quantities(&mut self, path: &str, element: &str, volume: f64) {
        let (class, value) = quantity_kind("GrossVolume", volume);
        let gross = self.add(format!("{class}({},$,$,{value},$)", text("GrossVolume")));
        let (class, value) = quantity_kind("NetVolume", volume);
        let net = self.add(format!("{class}({},$,$,{value},$)", text("NetVolume")));
        let gid = self.gid(&format!("{path}/qto/Qto_StairFlightBaseQuantities"));
        let qto = self.add(format!(
            "IFCELEMENTQUANTITY({gid},$,{},$,$,({gross},{net}))",
            text("Qto_StairFlightBaseQuantities")
        ));
        let gid = self.gid(&format!("{path}/qto/Qto_StairFlightBaseQuantities/rel"));
        self.add(format!(
            "IFCRELDEFINESBYPROPERTIES({gid},$,$,$,({element}),{qto})"
        ));
    }

    /// An element of the object's IFC class.
    fn element(
        &mut self,
        path: &str,
        ev: &Evaluated<'_>,
        info: &Info,
        index: usize,
        placement: &str,
        shape: Option<&str>,
    ) -> Result<String, Error> {
        let def = ev.object().definition();
        let class = def.ifc.class.to_uppercase();
        let name = match &info.name {
            Some(n) => text(n),
            None => text(&format!("{} {}", def.object.name, index + 1)),
        };
        let optional = |v: &Option<String>| v.as_deref().map_or_else(|| "$".into(), text);
        let (description, tag) = (optional(&info.description), optional(&info.tag));
        let predefined = def
            .ifc
            .predefined_type
            .as_ref()
            .and_then(|e| enum_value(ev, e));
        let object_type = def
            .ifc
            .object_type
            .as_ref()
            .and_then(|e| object_type_text(ev, e))
            .unwrap_or_else(|| "$".into());
        let predefined = predefined.unwrap_or_else(|| "$".into());
        let (class, predefined, object_type) = self.for_schema(&class, &predefined, &object_type);
        let gid = self.gid(path);
        let shape = shape.unwrap_or("$");
        let head = format!("{gid},$,{name},{description},{object_type},{placement},{shape},{tag}");
        Ok(self.add(match class.as_str() {
            // Overall height and width, predefined type, operation type (partitioning type
            // for a window), user-defined one.
            "IFCDOOR" | "IFCWINDOW" => {
                let (height, width) = (
                    self.attribute(ev, "OverallHeight", AttrKind::Length),
                    self.attribute(ev, "OverallWidth", AttrKind::Length),
                );
                let operation = self.attribute(ev, operation_name(&class), AttrKind::Enum);
                format!("{class}({head},{height},{width},{predefined},{operation},$)")
            }
            // A space: long name (the tag's place), composition type, predefined type,
            // elevation with flooring.
            "IFCSPACE" => format!("{class}({head},.ELEMENT.,{predefined},$)"),
            // Assembly place, predefined type.
            "IFCELEMENTASSEMBLY" => format!("{class}({head},$,{predefined})"),
            _ => format!("{class}({head},{predefined})"),
        }))
    }

    /// The type objects of the elements: one per object type and variant (the same object
    /// type with the same parameter values), declared by the project and related to its
    /// occurrences. A type's GlobalId comes from its key, not from its place in the list, so
    /// it does not change when elements are added or removed.
    fn types(&mut self, project: &str, occurrences: &[(&Evaluated<'_>, String)]) {
        // Variants in order of first use; the key is the object's name and its parameter values.
        let mut variants: Vec<(String, &Evaluated<'_>, Vec<String>, Vec<&Evaluated<'_>>)> =
            Vec::new();
        for (ev, id) in occurrences {
            let key = variant_key(ev);
            match variants.iter_mut().find(|(k, ..)| *k == key) {
                Some((_, _, ids, evs)) => {
                    ids.push(id.clone());
                    evs.push(*ev);
                }
                None => variants.push((key, *ev, vec![id.clone()], vec![*ev])),
            }
        }
        let mut declared = Vec::new();
        for (key, ev, ids, evs) in variants {
            let def = ev.object().definition();
            let class = format!("{}TYPE", def.ifc.class.to_uppercase());
            // IFC 4.3 has no type for an opening.
            if class == "IFCOPENINGELEMENTTYPE" {
                continue;
            }
            let predefined = def
                .ifc
                .predefined_type
                .as_ref()
                .and_then(|e| enum_value(ev, e))
                .unwrap_or_else(|| "$".into());
            let (class, predefined, element_type_given) = {
                let base = class.trim_end_matches("TYPE");
                let object_type = def
                    .ifc
                    .object_type
                    .as_ref()
                    .and_then(|e| object_type_text(ev, e))
                    .unwrap_or_else(|| "$".into());
                let (c, p, o) = self.for_schema(base, &predefined, &object_type);
                (format!("{c}TYPE"), p, o)
            };
            let gid = self.gid(&format!("type/{key}"));
            let name = text(&def.object.name);
            // Owner, name, description, applicable occurrence, property sets, representation
            // maps, tag, element type.
            let sets = self.lining_and_panel(&format!("type/{key}"), ev);
            let sets = if sets.is_empty() {
                "$".to_string()
            } else {
                format!("({})", sets.join(","))
            };
            // A user-defined type names itself (`ElementType`), as the occurrences do.
            let element_type = if predefined == ".USERDEFINED." {
                element_type_given
            } else {
                "$".into()
            };
            let head = format!("{gid},$,{name},$,$,{sets},$,$,{element_type}");
            let ty = self.add(match class.as_str() {
                // Predefined type, operation or partitioning type, parameter takes
                // precedence, user-defined one.
                "IFCDOORTYPE" | "IFCWINDOWTYPE" => {
                    // The operation type of the type only where its occurrences agree.
                    let all: Vec<String> = evs
                        .iter()
                        .map(|e| self.attribute(e, operation_name(&class), AttrKind::Enum))
                        .collect();
                    let operation = match all.first() {
                        Some(o) if o != "$" && all.iter().all(|x| x == o) => o.clone(),
                        _ => ".NOTDEFINED.".to_string(),
                    };
                    format!("{class}({head},{predefined},{operation},$,$)")
                }
                // The place where the furniture is assembled comes before the type.
                "IFCFURNITURETYPE" => format!("{class}({head},.NOTDEFINED.,{predefined})"),
                _ => format!("{class}({head},{predefined})"),
            });
            let gid = self.gid(&format!("type/{key}/rel"));
            self.add(format!(
                "IFCRELDEFINESBYTYPE({gid},$,$,$,({}),{ty})",
                ids.join(",")
            ));
            declared.push(ty);
        }
        if !declared.is_empty() {
            let gid = self.gid("project/declares");
            self.add(format!(
                "IFCRELDECLARES({gid},$,$,$,{project},({}))",
                declared.join(",")
            ));
        }
    }

    /// The `IfcMaterial` of a material key of the object (its `ifc_name`, else its label,
    /// else the key), made once per name. A material with a render colour also gets it as an
    /// `IfcSurfaceStyle` (an `IfcSurfaceStyleRendering` of an `IfcColourRgb`) through an
    /// `IfcMaterialDefinitionRepresentation`, in both IFC versions (spec chapter 4). The
    /// colour is for display only: no hatch, drawing or quantity reads it.
    fn material_of(&mut self, ev: &Evaluated<'_>, key: &str) -> String {
        let found = ev
            .object()
            .definition()
            .materials
            .iter()
            .flatten()
            .find(|(k, _)| k == key)
            .map(|(_, m)| {
                (
                    m.ifc_name.clone().unwrap_or_else(|| m.label.clone()),
                    m.colour.clone(),
                )
            });
        let (name, colour) = found.unwrap_or_else(|| (key.to_string(), None));
        if let Some(id) = self.materials.get(&name) {
            return id.clone();
        }
        let id = self.add(format!("IFCMATERIAL({})", text(&name)));
        self.materials.insert(name.clone(), id.clone());
        if let (Some(rgb), Some((_, model))) =
            (colour.as_deref().and_then(hex_rgb), self.project.clone())
        {
            let c = self.add(format!(
                "IFCCOLOURRGB($,{},{},{})",
                real(rgb[0]),
                real(rgb[1]),
                real(rgb[2])
            ));
            let rendering = self.add(format!(
                "IFCSURFACESTYLERENDERING({c},$,$,$,$,$,$,$,.NOTDEFINED.)"
            ));
            let style = self.add(format!(
                "IFCSURFACESTYLE({},.BOTH.,({rendering}))",
                text(&name)
            ));
            let styled = self.add(format!("IFCSTYLEDITEM($,({style}),$)"));
            let representation = self.add(format!(
                "IFCSTYLEDREPRESENTATION({model},'Style','Material',({styled}))"
            ));
            self.add(format!(
                "IFCMATERIALDEFINITIONREPRESENTATION($,$,({representation}),{id})"
            ));
        }
        id
    }

    /// The element's material: the layers of `opo::ifc.material_layer_set` as an
    /// `IfcMaterialLayerSetUsage` (the layer set is shared by every element of the same
    /// variant), else the materials of its parts as an `IfcMaterialConstituentSet`; related
    /// by `IfcRelAssociatesMaterial`.
    fn material(
        &mut self,
        path: &str,
        ev: &Evaluated<'_>,
        element: &str,
        parts: &[Part],
    ) -> Result<(), Error> {
        let def = ev.object().definition();
        let relating = if let Some(Json::Object(set)) = def.ifc.extra.get("material_layer_set") {
            self.layer_usage(ev, set)
        } else {
            None
        };
        let relating = match relating {
            Some(r) => Some(r),
            None => self.constituents(ev, parts),
        };
        if let Some(relating) = relating {
            let gid = self.gid(&format!("{path}/material"));
            self.add(format!(
                "IFCRELASSOCIATESMATERIAL({gid},$,$,$,({element}),{relating})"
            ));
        }
        Ok(())
    }

    /// An `IfcMaterialLayerSetUsage` of the layers an object's `material_layer_set` names.
    fn layer_usage(
        &mut self,
        ev: &Evaluated<'_>,
        set: &serde_json::Map<String, Json>,
    ) -> Option<String> {
        let Json::Array(layers) = set.get("layers").and_then(|e| feel(ev, e))? else {
            return None;
        };
        let key = format!("layers/{}", variant_key(ev));
        let layer_set = match self.layer_sets.get(&key) {
            Some(id) => id.clone(),
            None => {
                let mut refs = Vec::new();
                for layer in &layers {
                    let thickness = layer.get("thickness").and_then(Json::as_f64)?;
                    let material = layer.get("material").and_then(Json::as_str)?;
                    if thickness <= 0.0 {
                        continue;
                    }
                    let material = self.material_of(ev, material);
                    refs.push(self.add(format!(
                        "IFCMATERIALLAYER({material},{},$,$,$,$,$)",
                        real(thickness)
                    )));
                }
                if refs.is_empty() {
                    return None;
                }
                let name = text(&ev.object().definition().object.name);
                let id = self.add(format!(
                    "IFCMATERIALLAYERSET(({}),{name},$)",
                    refs.join(",")
                ));
                self.layer_sets.insert(key, id.clone());
                id
            }
        };
        let word = |name: &str, default: &str| -> String {
            match set.get(name).and_then(|e| feel(ev, e)) {
                Some(Json::String(s)) => s.to_uppercase(),
                _ => default.into(),
            }
        };
        let (direction, sense) = (
            word("LayerSetDirection", "AXIS2"),
            word("DirectionSense", "POSITIVE"),
        );
        let offset = set
            .get("OffsetFromReferenceLine")
            .and_then(|e| feel(ev, e))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        Some(self.add(format!(
            "IFCMATERIALLAYERSETUSAGE({layer_set},.{direction}.,.{sense}.,{},$)",
            real(offset)
        )))
    }

    /// An `IfcMaterialConstituentSet` of the materials of an element's parts: one constituent
    /// per part name and material, named by the part (or the material).
    fn constituents(&mut self, ev: &Evaluated<'_>, parts: &[Part]) -> Option<String> {
        let mut seen: Vec<(String, String)> = Vec::new();
        let mut refs = Vec::new();
        for part in parts {
            let Some(key) = &part.material else { continue };
            let material = self.material_of(ev, key);
            let name = part.part.clone().unwrap_or_else(|| key.clone());
            if seen.contains(&(name.clone(), material.clone())) {
                continue;
            }
            refs.push(self.add(format!(
                "IFCMATERIALCONSTITUENT({},$,{material},$,$)",
                text(&name)
            )));
            seen.push((name, material));
        }
        if refs.is_empty() {
            return None;
        }
        let name = text(&ev.object().definition().object.name);
        Some(self.add(format!(
            "IFCMATERIALCONSTITUENTSET({name},$,({}))",
            refs.join(",")
        )))
    }

    /// The object's property sets: its parameters and `opo::ifc` properties.
    fn psets(
        &mut self,
        path: &str,
        ev: &Evaluated<'_>,
        info: &Info,
        element: &str,
        measured: &Measured,
    ) -> Result<(), Error> {
        let object = ev.object();
        let def = object.definition();
        let kinds: BTreeMap<String, String> = object
            .parameters()
            .into_iter()
            .map(|p| (p.name, p.kind))
            .collect();
        let mut sets: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let by_kind = |ev: &Evaluated<'_>, name: &str, kind: &str| -> Option<String> {
            measure(kind, &ev.value(name).ok()?)
        };
        if let Some(set) = &def.ifc.parameter_pset {
            for (name, kind) in &kinds {
                if let Some(v) = by_kind(ev, name, kind) {
                    sets.entry(set.clone()).or_default().insert(name.clone(), v);
                }
            }
        }
        // A name listed in a property set takes its value from `bsi::ifc::prop::<name>` of
        // `opo::ifc.properties` first, then from the parameter of that name (proposal 0022).
        // A value of `null` is not written, and a name with neither source is not written.
        if let Some(Json::Object(map)) = &def.ifc.property_sets {
            for (set, props) in map {
                for prop in props
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Json::as_str)
                {
                    let key = format!("bsi::ifc::prop::{prop}");
                    let value = match def
                        .ifc
                        .properties
                        .iter()
                        .flatten()
                        .find(|(k, _)| **k == key)
                    {
                        Some((_, expr)) => {
                            feel(ev, expr).and_then(|v| template_measure(set, prop, &v))
                        }
                        None => {
                            let kind = kinds.get(prop).map(String::as_str).unwrap_or("");
                            by_kind(ev, prop, kind)
                        }
                    };
                    if let Some(v) = value {
                        sets.entry(set.clone()).or_default().insert(prop.into(), v);
                    }
                }
            }
        }
        for (key, expr) in def.ifc.properties.iter().flatten() {
            // `Pset.Prop`; attribute-level names (`bsi::ifc::prop::…`) are not written yet.
            let Some((set, prop)) = key.split_once('.') else {
                continue;
            };
            if key.contains("::") {
                continue;
            }
            if let Some(v) = feel(ev, expr).and_then(|v| measure("", &v)) {
                sets.entry(set.into()).or_default().insert(prop.into(), v);
            }
        }
        for p in &info.properties {
            sets.entry(p.set.clone())
                .or_default()
                .insert(p.name.clone(), p.value.measure());
        }
        // The project's own properties of this instance (proposal 0070) replace the object's.
        let resolved = instance::resolve(
            &info.ifc_properties,
            self.templates.as_deref(),
            &def.ifc.class,
            path,
        )?;
        for (set, name) in &resolved.remove {
            if let Some(props) = sets.get_mut(set) {
                props.remove(name);
            }
        }
        let mut own: BTreeMap<String, Vec<(String, instance::Written)>> = BTreeMap::new();
        for (set, name, written) in resolved.set {
            if let Some(props) = sets.get_mut(&set)
                && let Some(typed_in) = props.remove(&name)
                && let instance::Value::Single(v) = &written.value
                && *v != typed_in
            {
                // The instance wins; say so, naming both (proposal 0070).
                let note = format!(
                    "{path}: ifc_properties {set}.{name} is {v}, the object's own value {typed_in} is not written"
                );
                if !self.notes.contains(&note) {
                    self.notes.push(note);
                }
            }
            self.thermal |= written.thermal;
            own.entry(set).or_default().push((name, written));
        }
        for n in resolved.warnings {
            if !self.notes.contains(&n) {
                self.notes.push(n);
            }
        }
        for set in own.keys() {
            sets.entry(set.clone()).or_default();
        }
        for (set, props) in sets {
            let mut values: Vec<String> = props
                .iter()
                .map(|(name, v)| {
                    self.add(format!("IFCPROPERTYSINGLEVALUE({},$,{v},$)", text(name)))
                })
                .collect();
            for (name, w) in own.remove(&set).unwrap_or_default() {
                let description = w.description.as_deref().map_or("$".to_string(), text);
                let n = text(&name);
                values.push(self.add(match &w.value {
                    instance::Value::Single(v) => {
                        format!("IFCPROPERTYSINGLEVALUE({n},{description},{v},$)")
                    }
                    instance::Value::Enumerated(word) => format!(
                        "IFCPROPERTYENUMERATEDVALUE({n},{description},(IFCLABEL({})),$)",
                        text(word)
                    ),
                    instance::Value::List(items) => format!(
                        "IFCPROPERTYLISTVALUE({n},{description},({}),$)",
                        items.join(",")
                    ),
                }));
            }
            if values.is_empty() {
                continue;
            }
            let gid = self.gid(&format!("{path}/pset/{set}"));
            let pset = self.add(format!(
                "IFCPROPERTYSET({gid},$,{},$,({}))",
                text(&set),
                values.join(",")
            ));
            let gid = self.gid(&format!("{path}/pset/{set}/rel"));
            self.add(format!(
                "IFCRELDEFINESBYPROPERTIES({gid},$,$,$,({element}),{pset})"
            ));
        }
        self.quantities(path, ev, element, measured)
    }

    /// The connection points of a distribution element (`opo::ports`, spec §4.9a), each as an
    /// `IfcDistributionPort` nested in the element (`IfcRelNests`): its name, flow direction,
    /// port type and system type, placed at the port's position with its local z axis along
    /// the port's direction (pointing out of the element). `place` maps a point of the
    /// object's own coordinates to the element placement's coordinates; a direction is mapped
    /// as the difference of two points. A port whose `when` is not true, or whose position or
    /// direction is not three numbers, is left out. Sizes are not written yet (proposal 0066).
    fn ports(
        &mut self,
        path: &str,
        ev: &Evaluated<'_>,
        element: &str,
        element_placement: &str,
        place: &dyn Fn([f64; 3]) -> [f64; 3],
    ) {
        let Some(ports) = ev.object().definition().ports.as_ref() else {
            return;
        };
        let vector = |expr: &str| -> Option<[f64; 3]> {
            let Json::Array(a) = ev.value(expr).ok()? else {
                return None;
            };
            let n: Vec<f64> = a.iter().filter_map(Json::as_f64).collect();
            (n.len() == 3).then(|| [n[0], n[1], n[2]])
        };
        let mut made = Vec::new();
        for port in ports {
            if let Some(w) = &port.when
                && ev.value(w).ok() != Some(Json::Bool(true))
            {
                continue;
            }
            let (Some(at), Some(dir)) = (vector(&port.position), vector(&port.direction)) else {
                continue;
            };
            let from = place(at);
            let tip = place([at[0] + dir[0], at[1] + dir[1], at[2] + dir[2]]);
            let mut axis = [tip[0] - from[0], tip[1] - from[1], tip[2] - from[2]];
            let length = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
            if length < 1e-9 {
                continue;
            }
            axis = axis.map(|c| c / length);
            // A reference direction across the axis: up crossed with the axis, or x when the
            // axis is vertical.
            let across = if axis[2].abs() > 0.99 {
                [1.0, 0.0, 0.0]
            } else {
                let c = [-axis[1], axis[0], 0.0];
                let l = (c[0] * c[0] + c[1] * c[1]).sqrt();
                [c[0] / l, c[1] / l, 0.0]
            };
            let point = self.add(format!(
                "IFCCARTESIANPOINT(({},{},{}))",
                real(from[0]),
                real(from[1]),
                real(from[2])
            ));
            let z = self.add(format!(
                "IFCDIRECTION(({},{},{}))",
                real(axis[0]),
                real(axis[1]),
                real(axis[2])
            ));
            let x = self.add(format!(
                "IFCDIRECTION(({},{},{}))",
                real(across[0]),
                real(across[1]),
                real(across[2])
            ));
            let frame = self.add(format!("IFCAXIS2PLACEMENT3D({point},{z},{x})"));
            let pl = self.add(format!("IFCLOCALPLACEMENT({element_placement},{frame})"));
            let upper = |v: &str| {
                enum_value(ev, &Json::String(v.to_string()))
                    .unwrap_or_else(|| ".NOTDEFINED.".into())
            };
            let gid = self.gid(&format!("{path}/port/{}", port.name));
            made.push(self.add(format!(
                "IFCDISTRIBUTIONPORT({gid},$,{},$,$,{pl},$,{},{},{})",
                text(&port.name),
                upper(&port.flow_direction),
                upper(&port.port_type),
                upper(&port.system_type)
            )));
        }
        if !made.is_empty() {
            let gid = self.gid(&format!("{path}/ports"));
            self.add(format!(
                "IFCRELNESTS({gid},$,$,$,{element},({}))",
                made.join(",")
            ));
        }
    }

    /// The lining and panel properties of a door or window (`bsi::ifc::prop::Lining…`,
    /// `Panel…` in `opo::ifc.properties`), each as one predefined property set
    /// (`IfcDoorLiningProperties`, `IfcDoorPanelProperties`, `IfcWindowLiningProperties`,
    /// `IfcWindowPanelProperties`). IFC lets these sets define a type only, so they are the
    /// `HasPropertySets` of the door or window type, not of its occurrences. A set is written
    /// only when the object gives at least one of its properties; the others stay unset (`$`).
    /// Returns the sets written.
    fn lining_and_panel(&mut self, path: &str, ev: &Evaluated<'_>) -> Vec<String> {
        let mut written = Vec::new();
        use AttrKind::{Enum, Length};
        let door = match ev.object().definition().ifc.class.as_str() {
            "IfcDoor" => true,
            "IfcWindow" => false,
            _ => return written,
        };
        // Name, entity and attributes in IFC order; `None` is an attribute that is not a
        // property (the shape aspect style).
        type Fields = [(&'static str, Option<AttrKind>)];
        let door_lining: &Fields = &[
            ("LiningDepth", Some(Length)),
            ("LiningThickness", Some(Length)),
            ("ThresholdDepth", Some(Length)),
            ("ThresholdThickness", Some(Length)),
            ("TransomThickness", Some(Length)),
            ("TransomOffset", Some(Length)),
            ("LiningOffset", Some(Length)),
            ("ThresholdOffset", Some(Length)),
            ("CasingThickness", Some(Length)),
            ("CasingDepth", Some(Length)),
            ("ShapeAspectStyle", None),
            ("LiningToPanelOffsetX", Some(Length)),
            ("LiningToPanelOffsetY", Some(Length)),
        ];
        let door_panel: &Fields = &[
            ("PanelDepth", Some(Length)),
            ("PanelOperation", Some(Enum)),
            ("PanelWidth", Some(Length)),
            ("PanelPosition", Some(Enum)),
            ("ShapeAspectStyle", None),
        ];
        let window_lining: &Fields = &[
            ("LiningDepth", Some(Length)),
            ("LiningThickness", Some(Length)),
            ("TransomThickness", Some(Length)),
            ("MullionThickness", Some(Length)),
            ("FirstTransomOffset", Some(Length)),
            ("SecondTransomOffset", Some(Length)),
            ("FirstMullionOffset", Some(Length)),
            ("SecondMullionOffset", Some(Length)),
            ("ShapeAspectStyle", None),
            ("LiningOffset", Some(Length)),
            ("LiningToPanelOffsetX", Some(Length)),
            ("LiningToPanelOffsetY", Some(Length)),
        ];
        let window_panel: &Fields = &[
            ("OperationType", Some(Enum)),
            ("PanelPosition", Some(Enum)),
            ("FrameDepth", Some(Length)),
            ("FrameThickness", Some(Length)),
            ("ShapeAspectStyle", None),
        ];
        let sets: [(&str, &str, &Fields); 2] = if door {
            [
                ("Lining", "IFCDOORLININGPROPERTIES", door_lining),
                ("Panel", "IFCDOORPANELPROPERTIES", door_panel),
            ]
        } else {
            [
                ("Lining", "IFCWINDOWLININGPROPERTIES", window_lining),
                ("Panel", "IFCWINDOWPANELPROPERTIES", window_panel),
            ]
        };
        for (name, entity, fields) in sets {
            let values: Vec<String> = fields
                .iter()
                .map(|(n, kind)| match kind {
                    Some(k) => self.attribute(ev, n, *k),
                    None => "$".into(),
                })
                .collect();
            if values.iter().all(|v| v == "$") {
                continue;
            }
            let gid = self.gid(&format!("{path}/{name}"));
            let set = self.add(format!(
                "{entity}({gid},$,{},$,{})",
                text(name),
                values.join(",")
            ));
            written.push(set);
        }
        written
    }

    /// The object's quantity sets (`opo::ifc.quantities`): each quantity of `values` that
    /// evaluates to a number, as an `IfcQuantityLength`, `…Area`, `…Volume`, `…Weight` or
    /// `…Count` by its name, in an `IfcElementQuantity`. Quantities measured from the
    /// geometry (`from_geometry`) are written when they are volumes or weights.
    fn quantities(
        &mut self,
        path: &str,
        ev: &Evaluated<'_>,
        element: &str,
        measured: &Measured,
    ) -> Result<(), Error> {
        let sets = ev
            .object()
            .definition()
            .ifc
            .quantity_sets()
            .map_err(|e| Error(format!("opo::ifc.quantities: {e}")))?;
        for (set, q) in sets {
            let mut items = Vec::new();
            for (name, expr) in &q.values {
                let given = measured
                    .overrides
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, x)| *x);
                // A NaN override says "not measured": the quantity is left out.
                let Some(x) = given.or_else(|| feel(ev, expr).and_then(|v| v.as_f64())) else {
                    continue;
                };
                if x.is_nan() {
                    continue;
                }
                let (class, unit_value) = quantity_kind(name, x);
                items.push(self.add(format!("{class}({},$,$,{unit_value},$)", text(name))));
            }
            // Quantities listed under `from_geometry` that the exact solids give.
            for name in q.from_geometry.iter().flatten() {
                if q.values.contains_key(name) {
                    continue;
                }
                let Some(x) = measured.get(name) else {
                    continue;
                };
                let (class, unit_value) = quantity_kind(name, x);
                items.push(self.add(format!("{class}({},$,$,{unit_value},$)", text(name))));
            }
            if items.is_empty() {
                continue;
            }
            let gid = self.gid(&format!("{path}/qto/{set}"));
            let qto = self.add(format!(
                "IFCELEMENTQUANTITY({gid},$,{},$,$,({}))",
                text(&set),
                items.join(",")
            ));
            let gid = self.gid(&format!("{path}/qto/{set}/rel"));
            self.add(format!(
                "IFCRELDEFINESBYPROPERTIES({gid},$,$,$,({element}),{qto})"
            ));
        }
        Ok(())
    }

    fn finish(mut self, options: &Options) -> String {
        if self.thermal {
            // W/(m²K): watt, metre to the power -2 and kelvin to the power -1 (proposal 0070).
            let watt = self.add("IFCSIUNIT(*,.POWERUNIT.,$,.WATT.)");
            let metre = self.add("IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)");
            let kelvin = self.add("IFCSIUNIT(*,.THERMODYNAMICTEMPERATUREUNIT.,$,.KELVIN.)");
            let elements: Vec<String> = [(watt, 1), (metre, -2), (kelvin, -1)]
                .into_iter()
                .map(|(u, e)| self.add(format!("IFCDERIVEDUNITELEMENT({u},{e})")))
                .collect();
            let derived = self.add(format!(
                "IFCDERIVEDUNIT(({}),.THERMALTRANSMITTANCEUNIT.,$)",
                elements.join(",")
            ));
            let line = &mut self.lines[self.units_line];
            if let Some(at) = line.rfind("))") {
                line.insert_str(at, &format!(",{derived}"));
            }
        }
        let mut s = String::new();
        s.push_str("ISO-10303-21;\nHEADER;\n");
        let mut description = vec!["'ViewDefinition [ReferenceView]'".to_string()];
        if let Some(worst) = self.approximation {
            description.push(text(&format!(
                "opo: screw-shaped parts (helical rails, stringers) are approximated by cubic B-spline faces, at most {:.4} mm from the true helix",
                worst * 1000.0
            )));
        }
        for n in &self.notes {
            description.push(text(&format!("opo: {n}")));
        }
        let _ = writeln!(s, "FILE_DESCRIPTION(({}),'2;1');", description.join(","));
        let _ = writeln!(
            s,
            "FILE_NAME({},{},(''),(''),'opo-ifc {v}','opo-ifc {v}','');",
            text(&format!("{}.ifc", options.project)),
            text(&options.timestamp),
            v = env!("CARGO_PKG_VERSION"),
        );
        let _ = write!(
            s,
            "FILE_SCHEMA(('{}'));\nENDSEC;\nDATA;\n",
            options.schema.name()
        );
        for (i, line) in self.lines.iter().enumerate() {
            let _ = writeln!(s, "#{}={line};", i + 1);
        }
        s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        s
    }
}

/// Quantities measured from an element's exact solids (`from_geometry`).
#[derive(Debug, Default)]
struct Measured {
    gross_volume: Option<f64>,
    net_volume: Option<f64>,
    gross_weight: Option<f64>,
    net_weight: Option<f64>,
    length: Option<f64>,
    gross_footprint_area: Option<f64>,
    net_footprint_area: Option<f64>,
    gross_side_area: Option<f64>,
    net_side_area: Option<f64>,
    surface_area: Option<f64>,
    /// Quantities that replace the value the object's own formula gives, by IFC name: the net
    /// quantities of a host with objects in it.
    overrides: Vec<(&'static str, f64)>,
}

impl Measured {
    /// The volume of the parts, and their weight where every part's material has a density.
    /// The solids are written uncut, so gross and net are the same.
    fn of_parts(ev: &Evaluated<'_>, parts: &[Part]) -> Measured {
        // What each part adds to the parts before it: parts set into each other (hardware in
        // a sash) share space, which is counted once, with the part that comes first (opo-rs#441).
        let bodies: Vec<&Body> = parts.iter().map(|p| &p.body).collect();
        let shares = opo_recipe::exact::union_shares(&bodies)
            .unwrap_or_else(|| bodies.iter().map(|b| b.volume()).collect());
        let volume: f64 = shares.iter().sum();
        let materials = &ev.object().definition().materials;
        let mut weight = Some(0.0);
        for (p, share) in parts.iter().zip(&shares) {
            let density = p
                .material
                .as_ref()
                .and_then(|k| materials.iter().flatten().find(|(m, _)| m == k))
                .and_then(|(_, m)| m.density);
            weight = match (weight, density) {
                (Some(w), Some(d)) => Some(w + d * share),
                _ => None,
            };
        }
        // The footprint is exact for one part only; the plan areas of several parts may
        // overlap, and the sum would count the overlap twice.
        let footprint = match parts {
            [only] => footprint_area(&only.body),
            _ => None,
        };
        Measured {
            gross_volume: Some(volume),
            net_volume: Some(volume),
            gross_weight: weight,
            net_weight: weight,
            gross_footprint_area: footprint,
            net_footprint_area: footprint,
            // Like the footprint, exact for one part only: the faces of several parts may
            // touch or overlap.
            surface_area: match parts {
                [only] => only.body.surface_area(),
                _ => None,
            },
            // The length of a linear element is its extrusion distance, when the profile is
            // square to the direction. A slab's `Length` is not its thickness: not measured.
            length: match parts {
                [only]
                    if !ev
                        .object()
                        .definition()
                        .ifc
                        .class
                        .eq_ignore_ascii_case("IfcSlab") =>
                {
                    square_extrusion_length(&only.body)
                }
                _ => None,
            },
            ..Measured::default()
        }
    }

    /// A wall's quantities (`Qto_WallBaseQuantities`, proposal 0021). The footprint areas are
    /// the plan areas of the gross solid and of the net one (a void takes plan away only if it
    /// runs through the whole height); the side areas are the sections by the middle surface
    /// (a niche counts only where it passes the middle); the weights add up each layer's
    /// volume times its density. What cannot be measured exactly stays `None`.
    fn of_wall(
        ev: &Evaluated<'_>,
        sw: &opo_engine::SceneWall,
        solid: &Body,
        gross: f64,
        net: f64,
    ) -> Measured {
        let mut m = Measured {
            gross_volume: Some(gross),
            net_volume: Some(net),
            ..Measured::default()
        };
        let Some(section) = &sw.section else {
            return Self::of_curved_wall(ev, sw, solid, m);
        };
        let t = section.thickness;
        if t <= 0.0 {
            return m;
        }
        // Proposal 0021. Where every layer ends on the same line the wall has its thickness all
        // along and the section of its gross solid by the middle surface is the gross volume
        // over the thickness. Where layers end at different places (a T, proposal 0007) it is
        // not: the section is then measured on the middle line itself.
        let [bottom, top] = section.heights;
        let flat =
            section.top_line.is_empty() && section.bottom_line.is_empty() && section.face.is_none();
        let (front, back) = (section.left, section.left - t);
        let mid = section.left - t / 2.0;
        let chord = match section.path.as_slice() {
            [p, q] if flat => middle_chord(solid, *p, *q, mid),
            _ => None,
        };
        let mut gross_side = gross / t;
        let mut stepped = false;
        if let Some([a, b]) = chord {
            let on_line = (b - a) * (top - bottom);
            stepped = (on_line - gross_side).abs() > 1e-9 * gross_side.abs().max(1.0);
            gross_side = on_line;
        }
        m.gross_side_area = Some(gross_side);
        // Along the middle surface the length of the wall is the area over the height.
        let length_along = flat.then_some(gross_side / (top - bottom));
        let voids = &section.voids;
        let niches = voids.iter().any(|(_, v)| v.across.is_some());
        // A void reaches the middle surface when it runs through the wall or passes it.
        let reaches = |v: &opo_recipe::wrap::SectionVoid| {
            v.across
                .is_none_or(|[a, b]| a.min(b) < mid - 1e-9 && a.max(b) > mid + 1e-9)
        };
        m.net_side_area = if stepped {
            // Layers that end at different places: a void might lie where the wall is thinner
            // than `t`, so only a wall with nothing cut out is measured.
            (voids.is_empty() && close_to(net, gross)).then_some(gross_side)
        } else if !niches {
            // Every void runs through: its volume over the thickness is its area on the surface.
            Some(net / t)
        } else if !voids.iter().any(|(_, v)| reaches(v)) {
            Some(gross_side)
        } else if let (Some(len), true) = (length_along, voids.iter().all(|(r, v)| is_box(*r, v))) {
            let rects: Vec<[f64; 4]> = voids
                .iter()
                .filter(|(_, v)| reaches(v))
                .map(|([s0, s1], v)| {
                    [
                        s0.max(0.0),
                        s1.min(len),
                        v.z[0].max(bottom),
                        v.z[1].min(top),
                    ]
                })
                .filter(|r| r[1] > r[0] && r[3] > r[2])
                .collect();
            Some(gross_side - union_area(&rects))
        } else {
            None
        };
        if let Some(foot) = footprint_area(solid) {
            m.gross_footprint_area = Some(foot);
            m.length = Some(foot / t);
            // The wall above or below a void still covers the plan; only a void through the
            // whole height takes its plan away.
            let full =
                |v: &opo_recipe::wrap::SectionVoid| v.z[0] <= bottom + 1e-9 && v.z[1] >= top - 1e-9;
            let straight = section.path.len() == 2;
            m.net_footprint_area = if !voids.iter().any(|(_, v)| full(v)) && flat {
                Some(foot)
            } else if let (true, true, Some(len)) = (
                straight,
                voids.iter().all(|(r, v)| is_box(*r, v)),
                length_along,
            ) {
                let rects: Vec<[f64; 4]> = voids
                    .iter()
                    .filter(|(_, v)| full(v))
                    .map(|([s0, s1], v)| {
                        let [a, b] = v.across.unwrap_or([front, back]);
                        [
                            s0.max(0.0),
                            s1.min(len),
                            a.min(b).max(back),
                            a.max(b).min(front),
                        ]
                    })
                    .filter(|r| r[1] > r[0] && r[3] > r[2])
                    .collect();
                Some(foot - union_area(&rects))
            } else {
                None
            };
        }
        // Weights add up each layer's volume times its material's density. One layer is the
        // whole volume. Several layers use the engine's volume of each layer's part of the
        // joined wall (they may differ in length), when no layer wraps, no void is a niche and
        // the parts add up to the wall.
        let materials = &ev.object().definition().materials;
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
        let parts: Option<Vec<[f64; 2]>> = if section.layers.len() == 1 {
            Some(vec![[gross, net]])
        } else {
            let v = &sw.layer_volumes;
            (v.len() == section.layers.len()
                && !niches
                && section
                    .layers
                    .iter()
                    .all(|(l, _)| l.wrap == opo_recipe::wrap::Wrap::None)
                && close(v.iter().map(|p| p[0]).sum(), gross)
                && close(v.iter().map(|p| p[1]).sum(), net))
            .then(|| v.clone())
        };
        let mut share = parts.as_ref().map(|_| (0.0, 0.0));
        for (k, (_, key)) in section.layers.iter().enumerate() {
            let density = key
                .as_ref()
                .and_then(|k| materials.iter().flatten().find(|(m, _)| m == k))
                .and_then(|(_, m)| m.density);
            share = match (share, density, parts.as_ref()) {
                (Some((g, n)), Some(d), Some(p)) => Some((g + p[k][0] * d, n + p[k][1] * d)),
                _ => None,
            };
        }
        if let Some((g, n)) = share {
            m.gross_weight = Some(g);
            m.net_weight = Some(n);
        }
        m
    }

    /// The quantities of a wall along an arc, which has no vertical section (proposal 0021):
    /// the thickness is the sum of its layers, the side area its volume over the thickness
    /// (the middle surface is the mean of the two faces), and the net values are written only
    /// when nothing is cut out of the wall. Weights only for one layer.
    fn of_curved_wall(
        ev: &Evaluated<'_>,
        sw: &opo_engine::SceneWall,
        solid: &Body,
        mut m: Measured,
    ) -> Measured {
        let layers: Vec<(f64, Option<String>)> = match ev.value("layers") {
            Ok(Json::Array(a)) => a
                .iter()
                .map(|l| {
                    (
                        l["thickness"].as_f64().unwrap_or(0.0),
                        l["material"].as_str().map(str::to_string),
                    )
                })
                .collect(),
            _ => return m,
        };
        let t: f64 = layers.iter().map(|l| l.0).sum();
        let (Some(gross), Some(net)) = (m.gross_volume, m.net_volume) else {
            return m;
        };
        if t <= 0.0 {
            return m;
        }
        m.gross_side_area = Some(gross / t);
        let uncut = !matches!(sw.body, Body::Difference { .. });
        if uncut {
            m.net_side_area = m.gross_side_area;
        }
        if let Some(foot) = footprint_area(solid) {
            m.gross_footprint_area = Some(foot);
            m.length = Some(foot / t);
            if uncut {
                m.net_footprint_area = Some(foot);
            }
        }
        if let [(_, Some(key))] = layers.as_slice() {
            let density = ev
                .object()
                .definition()
                .materials
                .iter()
                .flatten()
                .find(|(k, _)| k == key)
                .and_then(|(_, m)| m.density);
            if let Some(d) = density {
                m.gross_weight = Some(gross * d);
                m.net_weight = Some(net * d);
            }
        }
        m
    }

    /// A quantity by its IFC name, if it was measured.
    fn get(&self, name: &str) -> Option<f64> {
        match name {
            "GrossVolume" => self.gross_volume,
            "NetVolume" => self.net_volume,
            "GrossWeight" => self.gross_weight,
            "NetWeight" => self.net_weight,
            "Length" => self.length,
            "GrossFootprintArea" | "GrossFootPrintArea" => self.gross_footprint_area,
            "NetFootprintArea" | "NetFootPrintArea" => self.net_footprint_area,
            "GrossSideArea" => self.gross_side_area,
            "NetSideArea" => self.net_side_area,
            "OuterSurfaceArea" | "GrossSurfaceArea" | "NetSurfaceArea" | "TotalSurfaceArea" => {
                self.surface_area
            }
            _ => None,
        }
    }
}

/// The distance of an extrusion whose direction is square to the plane of its profile, or
/// `None` (any other body, or a slanted extrusion).
fn square_extrusion_length(body: &Body) -> Option<f64> {
    let Body::Extrusion {
        outer,
        direction: d,
        ..
    } = body
    else {
        return None;
    };
    let n = outer.vector_area();
    let cross = [
        n[1] * d[2] - n[2] * d[1],
        n[2] * d[0] - n[0] * d[2],
        n[0] * d[1] - n[1] * d[0],
    ];
    let norm = |a: [f64; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    (norm(cross) <= 1e-9 * norm(n) * norm(*d)).then(|| norm(*d))
}

/// The area in plan of a solid made of vertical extrusions (its footprint), or `None`.
fn footprint_area(body: &Body) -> Option<f64> {
    match body {
        Body::Extrusion {
            outer,
            holes,
            direction,
        } if direction[0].abs() < 1e-9 && direction[1].abs() < 1e-9 => {
            let flat = |l: &Loop| l.vector_area()[2].abs();
            Some(flat(outer) - holes.iter().map(flat).sum::<f64>())
        }
        Body::Union { of } => of.iter().map(footprint_area).sum(),
        _ => None,
    }
}

/// How an attribute-level property is written.
#[derive(Clone, Copy)]
enum AttrKind {
    /// A number in metres.
    Length,
    /// An enumeration literal.
    Enum,
}

/// The enumeration attribute that follows the predefined type of a door or window type.
fn operation_name(class: &str) -> &'static str {
    if class.starts_with("IFCDOOR") {
        "OperationType"
    } else {
        "PartitioningType"
    }
}

/// The number in a part name that starts with `flight`, a space and digits, and then ends or goes
/// on after a space, a colon, a dash or an underscore: `flight 2` and `flight 2 treads` are the
/// flight 2, `flight 2b` and `flight` are not a numbered flight. The name is in lower case.
fn flight_number(lower: &str) -> Option<&str> {
    let rest = lower.strip_prefix("flight ")?;
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let (n, after) = rest.split_at(digits);
    let ends = after
        .chars()
        .next()
        .is_none_or(|c| matches!(c, ' ' | ':' | '-' | '_'));
    (digits > 0 && ends).then_some(n)
}

/// The predefined type of the `IfcStairFlight` of a stair, from the stair's predefined type:
/// `STRAIGHT`, `SPIRAL`, `CURVED`, else `NOTDEFINED`.
fn flight_type(ev: &Evaluated<'_>) -> &'static str {
    ev.object()
        .definition()
        .ifc
        .predefined_type
        .as_ref()
        .and_then(|e| enum_value(ev, e))
        .map_or("NOTDEFINED", |p| match p.trim_matches('.') {
            "STRAIGHT_RUN_STAIR" => "STRAIGHT",
            "SPIRAL_STAIR" => "SPIRAL",
            "CURVED_RUN_STAIR" => "CURVED",
            _ => "NOTDEFINED",
        })
}

/// Some of an element's parts that make one element below it.
struct Group {
    /// The IFC class, in capitals.
    class: &'static str,
    /// Its predefined type, in capitals.
    predefined: &'static str,
    /// Its name.
    name: String,
    /// The places of its parts in the element's parts.
    parts: Vec<usize>,
}

/// The parts below an element that names a decomposition (`opo::ifc.decomposition`), by the
/// element's class and the names of its parts:
/// - `IfcCurtainWall`: each part named `Panel…` is an `IfcPlate` (`CURTAIN_PANEL`), every
///   other one an `IfcMember` (`MULLION`);
/// - `IfcStair`: each part named `Landing…` is an `IfcSlab` (`LANDING`), parts named `…rail…`
///   make one `IfcRailing` (`HANDRAIL`), each part named `Flight 1`, `Flight 2`… is an
///   `IfcStairFlight` of its own (`Flight 2 Treads` too; parts with one number are one flight;
///   landing parts with one name are one landing), the rest one more
///   `IfcStairFlight`, whose type follows the
///   stair's predefined type (`STRAIGHT`, `SPIRAL`, `CURVED`, else `NOTDEFINED`);
/// - any other class: no parts below it.
///
/// Empty when the object names no decomposition or has nothing to decompose.
fn decompose(ev: &Evaluated<'_>, parts: &[Part]) -> Vec<Group> {
    let def = ev.object().definition();
    if !def.ifc.extra.contains_key("decomposition") {
        return Vec::new();
    }
    let named = |p: &Part| p.part.clone().unwrap_or_default();
    let mut groups: Vec<Group> = Vec::new();
    match def.ifc.class.to_uppercase().as_str() {
        "IFCCURTAINWALL" => {
            for (k, p) in parts.iter().enumerate() {
                let name = named(p);
                let panel = name.to_lowercase().starts_with("panel");
                let (class, predefined) = match panel {
                    true => ("IFCPLATE", "CURTAIN_PANEL"),
                    false => ("IFCMEMBER", "MULLION"),
                };
                let n = groups.iter().filter(|g| g.class == class).count() + 1;
                let base = if name.is_empty() {
                    if panel { "Panel" } else { "Member" }.to_string()
                } else {
                    name
                };
                groups.push(Group {
                    class,
                    predefined,
                    name: format!("{base} {n}"),
                    parts: vec![k],
                });
            }
        }
        "IFCSTAIR" => {
            let flight = flight_type(ev);
            let (mut flights, mut rails) = (Vec::new(), Vec::new());
            let mut numbered: Vec<Group> = Vec::new();
            // The landings seen: their lower-case names and their places in `groups`.
            let mut landings: Vec<(String, usize)> = Vec::new();
            for (k, p) in parts.iter().enumerate() {
                let name = named(p);
                let lower = name.to_lowercase();
                if lower.starts_with("landing") {
                    // Parts with one name are one landing (a block and its tread board).
                    match landings.iter_mut().find(|(n, _)| *n == lower) {
                        Some((_, g)) => groups[*g].parts.push(k),
                        None => {
                            let n = groups.iter().filter(|g| g.class == "IFCSLAB").count() + 1;
                            landings.push((lower.clone(), groups.len()));
                            groups.push(Group {
                                class: "IFCSLAB",
                                predefined: "LANDING",
                                name: format!("Landing {n}"),
                                parts: vec![k],
                            });
                        }
                    }
                } else if lower.contains("rail") {
                    rails.push(k);
                } else if let Some(n) = flight_number(&lower) {
                    // A part named `Flight 2` (or `Flight 2 Treads`…) belongs to the flight of
                    // that number; parts with the same number are the same flight.
                    let name = format!("Flight {n}");
                    match numbered.iter_mut().find(|g| g.name == name) {
                        Some(g) => g.parts.push(k),
                        None => numbered.push(Group {
                            class: "IFCSTAIRFLIGHT",
                            predefined: flight,
                            name,
                            parts: vec![k],
                        }),
                    }
                } else {
                    flights.push(k);
                }
            }
            // Numbered flights come first, in the order of their numbers, then any other
            // solids of the stair as one more flight.
            numbered.sort_by_key(|g| {
                g.name
                    .trim_start_matches("Flight ")
                    .parse::<u32>()
                    .unwrap_or(0)
            });
            let first = numbered.len();
            for (at, g) in numbered.into_iter().enumerate() {
                groups.insert(at, g);
            }
            if !flights.is_empty() {
                groups.insert(
                    first,
                    Group {
                        class: "IFCSTAIRFLIGHT",
                        predefined: flight,
                        name: format!("Flight {}", first + 1),
                        parts: flights,
                    },
                );
            }
            if !rails.is_empty() {
                groups.push(Group {
                    class: "IFCRAILING",
                    predefined: "HANDRAIL",
                    name: "Handrail".into(),
                    parts: rails,
                });
            }
        }
        _ => {}
    }
    groups
}

/// The pieces of a stair given with [`Free::with_members`], added to its parts (in the stair's
/// frame) and to its groups: one `IfcStairFlight` for each flight, one `IfcSlab` (`LANDING`) for
/// each landing, the rails of every flight in the one handrail.
fn add_members<'a>(
    f: &Free<'a, '_>,
    options: &Options,
    parts: &mut Vec<Part>,
    own: usize,
    groups: &mut Vec<Group>,
) -> Result<(), Error> {
    // The stair's own parts left as they are: when it names no decomposition they are its
    // first flight.
    if groups.is_empty() && own > 0 {
        let (rails, flights): (Vec<usize>, Vec<usize>) = (0..own).partition(|k| {
            parts[*k]
                .part
                .as_deref()
                .is_some_and(|n| n.to_lowercase().contains("rail"))
        });
        groups.push(Group {
            class: "IFCSTAIRFLIGHT",
            predefined: flight_type(f.object),
            name: "Flight 1".into(),
            parts: flights,
        });
        if !rails.is_empty() {
            groups.push(Group {
                class: "IFCRAILING",
                predefined: "HANDRAIL",
                name: "Handrail".into(),
                parts: rails,
            });
        }
    }
    let count = |groups: &[Group], class: &str| groups.iter().filter(|g| g.class == class).count();
    for m in &f.members {
        match m {
            Member::Flight {
                object,
                at,
                rotation,
                height,
            } => {
                let (sin, cos) = rotation.to_radians().sin_cos();
                let place = |q: [f64; 3]| {
                    [
                        at[0] + q[0] * cos - q[1] * sin,
                        at[1] + q[0] * sin + q[1] * cos,
                        q[2] + height,
                    ]
                };
                let (mut flights, mut rails) = (Vec::new(), Vec::new());
                for mut p in object.model(options.lod)? {
                    p.body = p.body.mapped(&place);
                    let name = p.part.clone().unwrap_or_default().to_lowercase();
                    let k = parts.len();
                    parts.push(p);
                    if name.contains("rail") {
                        rails.push(k);
                    } else {
                        flights.push(k);
                    }
                }
                if !flights.is_empty() {
                    let n = count(groups, "IFCSTAIRFLIGHT") + 1;
                    groups.push(Group {
                        class: "IFCSTAIRFLIGHT",
                        predefined: flight_type(object),
                        name: format!("Flight {n}"),
                        parts: flights,
                    });
                }
                if !rails.is_empty() {
                    match groups.iter_mut().find(|g| g.class == "IFCRAILING") {
                        Some(g) => g.parts.extend(rails),
                        None => groups.push(Group {
                            class: "IFCRAILING",
                            predefined: "HANDRAIL",
                            name: "Handrail".into(),
                            parts: rails,
                        }),
                    }
                }
            }
            Member::Landing { solids, name } => {
                let mut ks = Vec::new();
                for b in solids {
                    ks.push(parts.len());
                    parts.push(Part::new(b.clone()).with_part("Landing"));
                }
                let n = count(groups, "IFCSLAB") + 1;
                groups.push(Group {
                    class: "IFCSLAB",
                    predefined: "LANDING",
                    name: name.clone().unwrap_or_else(|| format!("Landing {n}")),
                    parts: ks,
                });
            }
        }
    }
    Ok(())
}

/// Something drawn in a plan.
enum PlanItem {
    /// A line or curve of a symbol.
    Curve(NurbsCurve),
    /// The outline of an area (a hole too).
    Outline(Loop),
}

/// The outlines of an area, holes included. A difference is its first part's outline.
fn outlines(p: &Profile) -> Vec<PlanItem> {
    match p {
        Profile::Area { outer, holes } => std::iter::once(outer)
            .chain(holes)
            .map(|l| PlanItem::Outline(l.clone()))
            .collect(),
        Profile::Union { of } => of.iter().flat_map(outlines).collect(),
        Profile::Difference { from, .. } => outlines(from),
    }
}

/// The faces of a body: a face, or the faces of a union.
fn collect_faces<'a>(b: &'a Body, out: &mut Vec<(&'a Loop, &'a [Loop])>) {
    match b {
        Body::Face { outer, holes } => out.push((outer, holes)),
        Body::Union { of } => of.iter().for_each(|x| collect_faces(x, out)),
        _ => {}
    }
}

/// The outlines seen from above of a solid made of vertical extrusions: the outer loop and
/// the holes of each. A difference gives its first part's outlines. Other solids give none.
fn body_outlines(b: &Body) -> Vec<PlanItem> {
    match b {
        Body::Extrusion {
            outer,
            holes,
            direction,
        } if direction[0].abs() < 1e-9 && direction[1].abs() < 1e-9 => std::iter::once(outer)
            .chain(holes)
            .map(|l| PlanItem::Outline(l.clone()))
            .collect(),
        Body::Union { of } => of.iter().flat_map(body_outlines).collect(),
        Body::Difference { from, .. } => body_outlines(from),
        _ => Vec::new(),
    }
}

/// The curves and area outlines of plan symbols.
fn symbol_items(symbols: &[DrawingItem]) -> Vec<PlanItem> {
    let mut out = Vec::new();
    for s in symbols {
        out.extend(s.curves.iter().cloned().map(PlanItem::Curve));
        if let Some(a) = &s.area {
            out.extend(outlines(a));
        }
    }
    out
}

/// Points of a loop, and its segments as indices into them.
type Indexed = (Vec<[f64; 2]>, Vec<Vec<usize>>);

/// A loop of lines and circular arcs as points and segments (two indices for a line,
/// three for an arc: start, a point on it, end), closed on the first point; `None` if a
/// curve is neither.
fn indexed(l: &Loop, local: &impl Fn([f64; 3]) -> [f64; 2]) -> Option<Indexed> {
    let mut points: Vec<[f64; 2]> = Vec::new();
    let mut segments = Vec::new();
    // Points within 0.01 mm are one point: the engine's own arithmetic leaves jogs of a few
    // micrometres in a profile, and a zero-length edge breaks some readers' boolean cuts.
    let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-5;
    let at = |p: [f64; 2], points: &mut Vec<[f64; 2]>| -> usize {
        match points.last() {
            Some(&q) if close(p, q) => points.len() - 1,
            _ => {
                points.push(p);
                points.len() - 1
            }
        }
    };
    for c in &l.0 {
        let start = at(local(*c.points.first()?), &mut points);
        match c.degree {
            1 if c.points.len() == 2 => {
                let end = at(local(c.points[1]), &mut points);
                segments.push(vec![start, end]);
            }
            2 if c.points.len() % 2 == 1 => {
                let mut from = start;
                for k in (0..c.points.len() - 1).step_by(2) {
                    let (p0, p1, p2) = (c.points[k], c.points[k + 1], c.points[k + 2]);
                    let w = c.weights[k + 1];
                    let ok = (c.weights[k] - 1.0).abs() < 1e-12
                        && (c.weights[k + 2] - 1.0).abs() < 1e-12
                        && circular(p0, p1, p2, w);
                    if !ok {
                        return None;
                    }
                    let m = std::array::from_fn(|i| {
                        (p0[i] + 2.0 * w * p1[i] + p2[i]) / (2.0 + 2.0 * w)
                    });
                    let mid = at(local(m), &mut points);
                    let to = at(local(p2), &mut points);
                    segments.push(vec![from, mid, to]);
                    from = to;
                }
            }
            _ => return None,
        }
    }
    // Close on the first point.
    if points.len() > 1 && close(points[0], *points.last()?) {
        let last = points.len() - 1;
        points.pop();
        for s in &mut segments {
            for i in s.iter_mut() {
                if *i == last {
                    *i = 0;
                }
            }
        }
    }
    merge_collinear(&mut points, &mut segments);
    (!segments.is_empty()).then_some((points, segments))
}

/// An outline made of straight edges where some edge is walked out and back (a zero-width
/// bridge joining two pieces, or a spike) split into its simple pieces, each with the holes
/// that lie in it; `None` when no edge is walked both ways, or the outline has curves.
///
/// Edges are first cut at every corner that lies on them, so that partly overlapping edges
/// cancel too. What is left is chained into loops; loops that turn the way the whole outline
/// does are pieces, the others are holes.
fn split_bridged(outer: &Loop, holes: &[Loop]) -> Option<Vec<(Loop, Vec<Loop>)>> {
    const TOL: f64 = 1e-5;
    let mut pts: Vec<[f64; 3]> = Vec::new();
    for c in &outer.0 {
        if c.degree != 1 || c.points.len() != 2 {
            return None;
        }
        pts.push(c.points[0]);
    }
    if pts.len() < 4 {
        return None;
    }
    // The plane's frame, from Newell's normal.
    let mut n = [0.0; 3];
    for k in 0..pts.len() {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let z = unit(n)?;
    let o = pts[0];
    let x = pts.iter().find_map(|p| {
        let e = sub(*p, o);
        unit(sub(e, scale(z, dot(e, z))))
    })?;
    let y = cross(z, x);
    let to2 = |p: [f64; 3]| {
        let e = sub(p, o);
        [dot(e, x), dot(e, y)]
    };
    let to3 = |q: [f64; 2]| {
        [
            o[0] + x[0] * q[0] + y[0] * q[1],
            o[1] + x[1] * q[0] + y[1] * q[1],
            o[2] + x[2] * q[0] + y[2] * q[1],
        ]
    };
    // Points, one per corner within TOL.
    let mut corners: Vec<[f64; 2]> = Vec::new();
    let id = |q: [f64; 2], corners: &mut Vec<[f64; 2]>| -> usize {
        if let Some(i) = corners
            .iter()
            .position(|c| (c[0] - q[0]).hypot(c[1] - q[1]) < TOL)
        {
            return i;
        }
        corners.push(q);
        corners.len() - 1
    };
    let ring: Vec<usize> = pts.iter().map(|p| id(to2(*p), &mut corners)).collect();
    let mut edges: Vec<(usize, usize)> = (0..ring.len())
        .map(|k| (ring[k], ring[(k + 1) % ring.len()]))
        .filter(|(a, b)| a != b)
        .collect();
    // Cut every edge at the corners that lie on it.
    let mut k = 0;
    while k < edges.len() {
        let (a, b) = edges[k];
        let (pa, pb) = (corners[a], corners[b]);
        let d = [pb[0] - pa[0], pb[1] - pa[1]];
        let len = d[0].hypot(d[1]);
        let mut cut: Option<(usize, f64)> = None;
        for (c, q) in corners.iter().enumerate() {
            if c == a || c == b {
                continue;
            }
            let t = ((q[0] - pa[0]) * d[0] + (q[1] - pa[1]) * d[1]) / (len * len);
            let off = ((q[0] - pa[0]) * d[1] - (q[1] - pa[1]) * d[0]).abs() / len;
            if t > 0.0 && t < 1.0 && off < TOL && t * len > TOL && (1.0 - t) * len > TOL {
                cut = Some((c, t));
                break;
            }
        }
        if let Some((c, _)) = cut {
            edges[k] = (a, c);
            edges.push((c, b));
        } else {
            k += 1;
        }
    }
    // Cancel an edge walked both ways.
    let mut alive = vec![true; edges.len()];
    let mut cancelled = false;
    for i in 0..edges.len() {
        if !alive[i] {
            continue;
        }
        if let Some(j) =
            (i + 1..edges.len()).find(|&j| alive[j] && edges[j] == (edges[i].1, edges[i].0))
        {
            alive[i] = false;
            alive[j] = false;
            cancelled = true;
        }
    }
    if !cancelled {
        return None;
    }
    let rest: Vec<(usize, usize)> = edges
        .iter()
        .zip(&alive)
        .filter(|(_, a)| **a)
        .map(|(e, _)| *e)
        .collect();
    // Chain what is left into loops.
    let mut used = vec![false; rest.len()];
    let mut loops: Vec<Vec<usize>> = Vec::new();
    for s in 0..rest.len() {
        if used[s] {
            continue;
        }
        used[s] = true;
        let mut l = vec![rest[s].0];
        let mut at = rest[s].1;
        while at != l[0] {
            l.push(at);
            let next = (0..rest.len()).find(|&e| !used[e] && rest[e].0 == at)?;
            used[next] = true;
            at = rest[next].1;
        }
        loops.push(l);
    }
    let area = |l: &[usize]| -> f64 {
        (0..l.len())
            .map(|k| {
                let (a, b) = (corners[l[k]], corners[l[(k + 1) % l.len()]]);
                a[0] * b[1] - a[1] * b[0]
            })
            .sum::<f64>()
            / 2.0
    };
    let whole: f64 = {
        let r: Vec<usize> = ring.clone();
        area(&r)
    };
    let inside = |l: &[usize], q: [f64; 2]| -> bool {
        let mut c = false;
        for k in 0..l.len() {
            let (a, b) = (corners[l[k]], corners[l[(k + 1) % l.len()]]);
            if (a[1] > q[1]) != (b[1] > q[1])
                && q[0] < (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]) + a[0]
            {
                c = !c;
            }
        }
        c
    };
    let (mut pieces, mut inner): (Vec<Vec<usize>>, Vec<Vec<usize>>) = (Vec::new(), Vec::new());
    for l in loops {
        if l.len() < 3 || area(&l).abs() < 1e-9 {
            continue;
        }
        if area(&l) * whole >= 0.0 {
            pieces.push(l);
        } else {
            inner.push(l);
        }
    }
    if pieces.is_empty() {
        return None;
    }
    let poly = |l: &[usize]| Loop::polygon(&l.iter().map(|&c| to3(corners[c])).collect::<Vec<_>>());
    let mut out: Vec<(Loop, Vec<Loop>)> = pieces.iter().map(|l| (poly(l), Vec::new())).collect();
    for h in inner {
        let q = corners[h[0]];
        // A hole the bridge made lies in the piece that holds it.
        if let Some(i) = pieces.iter().position(|p| inside(p, q)) {
            out[i].1.push(poly(&h));
        }
    }
    // Holes the outline already had.
    for h in holes {
        let q = to2(h.0.first()?.points[0]);
        if let Some(i) = pieces.iter().position(|p| inside(p, q)) {
            out[i].1.push(h.clone());
        }
    }
    Some(out)
}

/// A colour `#rrggbb` as red, green and blue between 0 and 1; `None` for any other text.
fn hex_rgb(c: &str) -> Option<[f64; 3]> {
    let h = c.strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let v = |i: usize| {
        u8::from_str_radix(&h[i..i + 2], 16)
            .ok()
            .map(|x| f64::from(x) / 255.0)
    };
    Some([v(0)?, v(2)?, v(4)?])
}

/// Joins two straight segments that meet on one line and run the same way into one segment,
/// so a profile has no needless vertex (within 0.01 mm of the line). A wall outline that goes
/// on in a straight line past a join has such a vertex; it makes the OpenCascade kernel of
/// IfcOpenShell fail a boolean cut (the wall comes back uncut), and it adds nothing to the
/// shape. The points no segment uses any more are dropped.
fn merge_collinear(points: &mut Vec<[f64; 2]>, segments: &mut Vec<Vec<usize>>) {
    // A straight segment from a point to itself (two corners within 0.01 mm) has no length.
    segments.retain(|s| !(s.len() == 2 && s[0] == s[1]));
    loop {
        let n = segments.len();
        let mut found = None;
        for i in 0..n {
            let j = (i + 1) % n;
            if i == j || segments[i].len() != 2 || segments[j].len() != 2 {
                continue;
            }
            let (a, b, c) = (segments[i][0], segments[i][1], segments[j][1]);
            if segments[j][0] != b || a == c {
                continue;
            }
            let u = [points[b][0] - points[a][0], points[b][1] - points[a][1]];
            let ac = [points[c][0] - points[a][0], points[c][1] - points[a][1]];
            let len = ac[0].hypot(ac[1]);
            let off = (ac[0] * u[1] - ac[1] * u[0]).abs();
            // b lies within 0.01 mm of the line from a to c: between them, or past one of
            // them (a spike of no width, where the outline runs out and back on one line).
            if len > 0.0 && off <= 1e-5 * len {
                found = Some((i, j, c));
                break;
            }
        }
        let Some((i, j, c)) = found else { break };
        segments[i][1] = c;
        segments.remove(j);
    }
    // Drop the points that no segment uses, and renumber.
    let mut used = vec![false; points.len()];
    for s in segments.iter() {
        for &k in s {
            used[k] = true;
        }
    }
    let mut new_index = vec![0usize; points.len()];
    let mut kept = Vec::new();
    for (k, p) in points.iter().enumerate() {
        if used[k] {
            new_index[k] = kept.len();
            kept.push(*p);
        }
    }
    for s in segments.iter_mut() {
        for k in s.iter_mut() {
            *k = new_index[*k];
        }
    }
    *points = kept;
}

/// Whether a rational quadratic span is a circular arc: its control triangle is isosceles
/// and the middle weight is the cosine of the angle between chord and tangent.
fn circular(p0: [f64; 3], p1: [f64; 3], p2: [f64; 3], w: f64) -> bool {
    let (a, b, chord) = (sub(p1, p0), sub(p1, p2), sub(p2, p0));
    let (la, lb, lc) = (dot(a, a).sqrt(), dot(b, b).sqrt(), dot(chord, chord).sqrt());
    if la < 1e-12 || lc < 1e-12 {
        return false;
    }
    (la - lb).abs() < 1e-9 * la.max(1.0) && (dot(a, chord) / (la * lc) - w).abs() < 1e-9
}

/// The box round the model of a free object, in its own coordinates.
fn host_bounds(f: &Free<'_, '_>, lod: Lod) -> Option<([f64; 3], [f64; 3])> {
    let parts = f.object.model(lod).ok()?;
    let mut out: Option<([f64; 3], [f64; 3])> = None;
    for part in &parts {
        let (lo, hi) = opo_recipe::chord::bounds(&part.body)?;
        out = Some(match out {
            None => (lo, hi),
            Some((a, b)) => (
                [a[0].min(lo[0]), a[1].min(lo[1]), a[2].min(lo[2])],
                [b[0].max(hi[0]), b[1].max(hi[1]), b[2].max(hi[2])],
            ),
        });
    }
    out
}

/// The opening an object cuts in its host, as `IfcOpeningElement`s: each voids the host, the
/// first, the opening proper, is filled by the object `id`.
///
/// An opening that is a union with a curved member (a round window and the notches for its
/// sill boards) touches its notches along a line only. Readers that fuse the openings of a
/// host before cutting it drop such notches, so each member voids the host by itself.
#[allow(clippy::too_many_arguments)]
fn write_openings(
    w: &mut Writer,
    body_ctx: &str,
    path: &str,
    host_id: &str,
    id: &str,
    void: &Body,
    opening_pl: &str,
    fills: bool,
) -> Result<(), Error> {
    let members: Vec<&Body> = match void {
        Body::Union { of }
            if of.len() > 1
                && of
                    .iter()
                    .any(|m| opo_recipe::convex::from_body(m).is_none()) =>
        {
            of.iter().collect()
        }
        _ => vec![void],
    };
    for (n, member) in members.into_iter().enumerate() {
        let shape = w.shape(body_ctx, std::slice::from_ref(member))?;
        let (key, rel) = if n == 0 {
            ("opening".to_string(), "voids".to_string())
        } else {
            (format!("opening-{n}"), format!("voids-{n}"))
        };
        let gid = w.gid(&format!("{path}/{key}"));
        let opening = w.add(format!(
            "IFCOPENINGELEMENT({gid},$,'Opening',$,$,{opening_pl},{},$,.OPENING.)",
            shape.as_deref().unwrap_or("$")
        ));
        let gid = w.gid(&format!("{path}/{rel}"));
        w.add(format!(
            "IFCRELVOIDSELEMENT({gid},$,$,$,{host_id},{opening})"
        ));
        if n == 0 && fills {
            let gid = w.gid(&format!("{path}/fills"));
            w.add(format!("IFCRELFILLSELEMENT({gid},$,$,$,{opening},{id})"));
        }
    }
    Ok(())
}

/// The path of an element in the GlobalIds: its key where the application gave one, else its
/// kind and its place in its list.
fn element_path(kind: &str, i: usize, info: &Info) -> String {
    match &info.key {
        Some(key) => format!("key/{key}"),
        None => format!("{kind}/{i}"),
    }
}

/// The path of a storey (or of what belongs to it) in the GlobalIds: the first storey keeps
/// the path it always had.
fn storey_path(k: usize, tail: &str) -> String {
    match k {
        0 => format!("storey{tail}"),
        _ => format!("storey/{k}{tail}"),
    }
}

/// What makes two elements the same variant of a type: the object's name and the values of
/// all its parameters.
fn variant_key(ev: &Evaluated<'_>) -> String {
    let object = ev.object();
    let values: Vec<String> = object
        .parameters()
        .iter()
        .map(|p| {
            let v = ev.value(&p.name).unwrap_or(Json::Null);
            format!("{}={v}", p.name)
        })
        .collect();
    format!("{}|{}", object.definition().object.name, values.join(";"))
}

/// A FEEL expression of `opo::ifc` evaluated (a non-string is a literal).
fn feel(ev: &Evaluated<'_>, e: &Json) -> Option<Json> {
    match e {
        Json::String(s) => ev.value(s).ok(),
        other => Some(other.clone()),
    }
}

/// An IFC enumeration value (`.DOOR.`) from `opo::ifc.predefinedType`. A bare name in
/// capitals that is not a formula's name (`DOOR`) is taken as the value itself.
/// An element's `ObjectType` (a type's `ElementType`): the text its expression gives. A bare
/// name that is no expression of the object (`FIN`) is taken as the text itself.
fn object_type_text(ev: &Evaluated<'_>, e: &Json) -> Option<String> {
    match feel(ev, e) {
        Some(Json::String(s)) if !s.is_empty() => Some(text(&s)),
        Some(_) => None,
        None => match e {
            Json::String(s) if !s.is_empty() => Some(text(s)),
            _ => None,
        },
    }
}

fn enum_value(ev: &Evaluated<'_>, e: &Json) -> Option<String> {
    let is_enum = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    };
    let v = match feel(ev, e) {
        Some(v) => v,
        None => match e {
            Json::String(s) if is_enum(s) => Json::String(s.clone()),
            _ => return None,
        },
    };
    match v {
        Json::String(s) if is_enum(&s) => Some(format!(".{s}.")),
        _ => None,
    }
}

/// A property value as a typed IFC measure, by parameter kind (or by its JSON type).
fn measure(kind: &str, v: &Json) -> Option<String> {
    Some(match (kind, v) {
        (_, Json::Null) => return None,
        ("length", Json::Number(n)) => format!("IFCLENGTHMEASURE({})", real(n.as_f64()?)),
        // Angles are stored in degrees (decision 0005); the file's unit is the radian.
        ("angle", Json::Number(n)) => {
            format!("IFCPLANEANGLEMEASURE({})", real(n.as_f64()?.to_radians()))
        }
        ("integer", Json::Number(n)) => format!("IFCINTEGER({})", n.as_f64()?.round() as i64),
        (_, Json::Number(n)) => format!("IFCREAL({})", real(n.as_f64()?)),
        (_, Json::Bool(b)) => format!("IFCBOOLEAN({})", if *b { ".T." } else { ".F." }),
        ("choice" | "text" | "material" | "colour" | "", Json::String(s)) => {
            format!("IFCLABEL({})", text(s))
        }
        _ => return None,
    })
}

/// A value typed by the IFC property template of its set where the writer knows it
/// (proposal 0022 §3): the lining and panel sets of a door. Otherwise by the JSON type.
///
/// The types are those of the IFC 4.3 templates: thicknesses that may be 0 (a door with no
/// threshold, a lining or transom of no thickness) are `IfcNonNegativeLengthMeasure`, the
/// other lengths `IfcPositiveLengthMeasure`, which cannot hold 0.
fn template_measure(set: &str, name: &str, v: &Json) -> Option<String> {
    let number = v.as_f64();
    match (set, name, number) {
        (
            "Pset_DoorLiningProperties",
            "LiningThickness" | "ThresholdThickness" | "TransomThickness",
            Some(x),
        ) => Some(format!("IFCNONNEGATIVELENGTHMEASURE({})", real(x))),
        (
            "Pset_DoorLiningProperties",
            "LiningDepth" | "ThresholdDepth" | "CasingThickness" | "CasingDepth",
            Some(x),
        )
        | ("Pset_DoorPanelProperties", "PanelDepth", Some(x)) => {
            Some(format!("IFCPOSITIVELENGTHMEASURE({})", real(x)))
        }
        ("Pset_DoorPanelProperties", "PanelWidth", Some(x)) => {
            Some(format!("IFCNORMALISEDRATIOMEASURE({})", real(x)))
        }
        _ => measure("", v),
    }
}

/// Whether a void is the box of its range along the wall and its height (its outline, if it
/// has one, fills that box: not an arch).
fn is_box(range: [f64; 2], v: &opo_recipe::wrap::SectionVoid) -> bool {
    let area: f64 = v
        .outline
        .iter()
        .map(|poly| {
            let n = poly.len();
            (0..n)
                .map(|i| poly[i][0] * poly[(i + 1) % n][1] - poly[(i + 1) % n][0] * poly[i][1])
                .sum::<f64>()
                .abs()
                / 2.0
        })
        .sum();
    v.outline.is_empty() || (area - (range[1] - range[0]) * (v.z[1] - v.z[0])).abs() < 1e-9
}

/// Whether two numbers are equal to 1e-9 of the larger (or of 1).
fn close_to(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// Where the line through the straight path `p`–`q` moved `offset` to its left cuts the plan of
/// a solid: the distances from `p` along the path where it enters and leaves, if it does so
/// once. `None` when the solid is not a vertical prism of straight edges, the line passes
/// through a corner or along an edge (the answer would depend on how the corner is read), or
/// it cuts the plan more than once.
fn middle_chord(solid: &Body, p: [f64; 2], q: [f64; 2], offset: f64) -> Option<[f64; 2]> {
    let Body::Extrusion {
        outer,
        holes,
        direction,
    } = solid
    else {
        return None;
    };
    if direction[0].abs() > 1e-9 || direction[1].abs() > 1e-9 {
        return None;
    }
    let len = ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt();
    if len <= 0.0 {
        return None;
    }
    let d = [(q[0] - p[0]) / len, (q[1] - p[1]) / len];
    let o = [p[0] - d[1] * offset, p[1] + d[0] * offset];
    // Position of a point: along the line, and across it (positive to the left).
    let at = |c: [f64; 3]| {
        let v = [c[0] - o[0], c[1] - o[1]];
        (v[0] * d[0] + v[1] * d[1], v[1] * d[0] - v[0] * d[1])
    };
    let mut crossings = Vec::new();
    for l in std::iter::once(outer).chain(holes) {
        for curve in &l.0 {
            if curve.degree != 1 {
                return None;
            }
            for w in curve.points.windows(2) {
                let ((s0, c0), (s1, c1)) = (at(w[0]), at(w[1]));
                if c0.abs() < 1e-9 || c1.abs() < 1e-9 {
                    return None;
                }
                if (c0 < 0.0) != (c1 < 0.0) {
                    crossings.push(s0 + (s1 - s0) * c0 / (c0 - c1));
                }
            }
        }
    }
    crossings.sort_by(f64::total_cmp);
    match crossings.as_slice() {
        [a, b] => Some([*a, *b]),
        _ => None,
    }
}

/// A point moved by an affine map of three rows `[a, b, c, t]`.
fn apply(m: &[[f64; 4]; 3], p: [f64; 3]) -> [f64; 3] {
    let row = |r: &[f64; 4]| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3];
    [row(&m[0]), row(&m[1]), row(&m[2])]
}

/// The area of the union of axis-aligned rectangles `[x0, x1, y0, y1]`.
fn union_area(rects: &[[f64; 4]]) -> f64 {
    let mut xs: Vec<f64> = rects.iter().flat_map(|r| [r[0], r[1]]).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    xs.windows(2)
        .map(|w| {
            let mut ys: Vec<[f64; 2]> = rects
                .iter()
                .filter(|r| r[0] <= w[0] && r[1] >= w[1])
                .map(|r| [r[2], r[3]])
                .collect();
            ys.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let (mut covered, mut end) = (0.0, f64::NEG_INFINITY);
            for [lo, hi] in ys {
                let lo = lo.max(end);
                if hi > lo {
                    covered += hi - lo;
                }
                end = end.max(hi);
            }
            covered * (w[1] - w[0])
        })
        .sum()
}

/// The IFC quantity entity and its value for a quantity by its name (the names of the
/// `Qto_…BaseQuantities` sets): areas, volumes and weights by their last word, counts by
/// `NumberOf…`, everything else (`Length`, `Width`, `Height`, `Perimeter`…) a length. Values
/// are in the file's units: metres, square and cubic metres, kilograms.
fn quantity_kind(name: &str, x: f64) -> (&'static str, String) {
    let class = if name.starts_with("NumberOf") {
        "IFCQUANTITYCOUNT"
    } else if name.ends_with("Area") {
        "IFCQUANTITYAREA"
    } else if name.ends_with("Volume") {
        "IFCQUANTITYVOLUME"
    } else if name.ends_with("Weight") {
        "IFCQUANTITYWEIGHT"
    } else {
        "IFCQUANTITYLENGTH"
    };
    (class, real(x))
}

/// The distinct knots of a knot vector and how often each is repeated.
fn knot_runs(knots: &[f64]) -> (Vec<usize>, Vec<f64>) {
    let mut mults: Vec<usize> = Vec::new();
    let mut values: Vec<f64> = Vec::new();
    for &k in knots {
        match values.last() {
            Some(&last) if (k - last).abs() <= 1e-12 * last.abs().max(1.0) => {
                *mults.last_mut().expect("a run") += 1;
            }
            _ => {
                values.push(k);
                mults.push(1);
            }
        }
    }
    (mults, values)
}

/// A STEP real: always with a decimal point, exponent in capitals.
/// What kind of solid an IFC item is, which decides the representation type of the shape.
#[derive(Clone, Copy, PartialEq)]
enum SolidKind {
    /// An extruded or revolved area solid.
    Swept,
    /// A boolean result.
    Csg,
    /// An advanced B-rep (a loft body).
    Brep,
    /// A faceted B-rep (a polyhedron, proposal 0060).
    Faceted,
}

fn real(x: f64) -> String {
    let x = if x.abs() < 1e-12 { 0.0 } else { x };
    let s = format!("{x:?}");
    match s.split_once('e') {
        Some((m, e)) => {
            let m = if m.contains('.') {
                m.to_string()
            } else {
                format!("{m}.")
            };
            format!("{m}E{e}")
        }
        None => s,
    }
}

/// A STEP string: quotes and backslashes doubled, other than printable ASCII as `\X2\`.
fn text(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            _ => {
                out.push_str("\\X2\\");
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "{u:04X}");
                }
                out.push_str("\\X0\\");
            }
        }
    }
    out.push('\'');
    out
}

/// The IFC GlobalId (22 characters) of a path under a seed: a name-based UUID in IFC's
/// base 64.
pub fn global_id(seed: &str, path: &str) -> String {
    const CHARS: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$";
    // The namespace is the UUID of `opo-format.org/ifc`, itself name-based (URL namespace).
    let ns = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, b"https://opo-format.org/ifc");
    let id = uuid::Uuid::new_v5(&ns, format!("{seed}/{path}").as_bytes()).as_u128();
    let mut out = String::with_capacity(22);
    out.push(CHARS[(id >> 126) as usize] as char);
    for i in (0..21).rev() {
        out.push(CHARS[((id >> (6 * i)) & 63) as usize] as char);
    }
    out
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(a, a).sqrt();
    (l > 1e-12).then(|| scale(a, 1.0 / l))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hex_colour_becomes_red_green_blue_between_zero_and_one() {
        assert_eq!(super::hex_rgb("#ff0000"), Some([1.0, 0.0, 0.0]));
        let grey = super::hex_rgb("#808080").unwrap();
        assert!((grey[0] - 128.0 / 255.0).abs() < 1e-12);
        assert_eq!(super::hex_rgb("red"), None);
        assert_eq!(super::hex_rgb("#12345"), None);
        assert_eq!(super::hex_rgb("#12345g"), None);
    }

    #[test]
    fn an_outline_with_a_zero_width_bridge_splits_into_its_pieces() {
        // Two unit squares joined by a bridge along y = 0 that is walked out and back.
        let l = Loop::polygon(&[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [3.0, 1.0, 0.0],
            [2.0, 1.0, 0.0],
            [2.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]);
        let pieces = split_bridged(&l, &[]).expect("split");
        assert_eq!(pieces.len(), 2);
        // A plain square is left alone.
        let sq = Loop::polygon(&[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]);
        assert!(split_bridged(&sq, &[]).is_none());
    }

    #[test]
    fn a_needless_vertex_in_a_profile_is_dropped() {
        // Three points on one line (the middle one 0.8 micrometres off it) are one segment.
        let mut points = vec![
            [0.0, 0.0],
            [0.0276, 0.0],
            [0.125, 3.5e-6],
            [0.125, 1.0],
            [0.0, 1.0],
        ];
        let mut segments = vec![vec![0, 1], vec![1, 2], vec![2, 3], vec![3, 4], vec![4, 0]];
        merge_collinear(&mut points, &mut segments);
        assert_eq!(points.len(), 4, "{points:?}");
        assert_eq!(segments.len(), 4, "{segments:?}");
        // A corner stays a corner.
        let mut points = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut segments = vec![vec![0, 1], vec![1, 2], vec![2, 3], vec![3, 0]];
        merge_collinear(&mut points, &mut segments);
        assert_eq!((points.len(), segments.len()), (4, 4));
        // A spike (the outline runs out along a line and back) is dropped.
        let mut points = vec![[0.0, 0.0], [2.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut segments = vec![vec![0, 1], vec![1, 2], vec![2, 3], vec![3, 4], vec![4, 0]];
        merge_collinear(&mut points, &mut segments);
        assert_eq!((points.len(), segments.len()), (4, 4));
        // A segment from a point to itself is dropped.
        let mut points = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut segments = vec![vec![0, 1], vec![1, 1], vec![1, 2], vec![2, 3], vec![3, 0]];
        merge_collinear(&mut points, &mut segments);
        assert_eq!((points.len(), segments.len()), (4, 4));
    }

    use super::*;

    /// A file with one proxy element made of the given solids.
    fn file_of(bodies: &[Body]) -> String {
        let mut w = Writer::new("test");
        let o = w.point3([0.0; 3]);
        let wcs = w.add(format!("IFCAXIS2PLACEMENT3D({o},$,$)"));
        let ctx = w.add(format!(
            "IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,{wcs},$)"
        ));
        let shape = w.shape(&ctx, bodies).unwrap().unwrap();
        let pl = w.add(format!("IFCLOCALPLACEMENT($,{wcs})"));
        let gid = w.gid("proxy");
        w.add(format!(
            "IFCBUILDINGELEMENTPROXY({gid},$,'Proxy',$,$,{pl},{shape},$,$)"
        ));
        w.finish(&Options::default())
    }

    #[test]
    fn arcs_are_rational_b_splines_and_holes_are_voids() {
        let outer = Loop::circle([1.0, 2.0], 0.5, 0.0);
        let hole = Loop::circle([1.0, 2.0], 0.2, 0.0).reversed();
        let tube = Body::Extrusion {
            outer,
            holes: vec![hole],
            direction: [0.0, 0.0, 3.0],
        };
        let f = file_of(std::slice::from_ref(&tube));
        assert!(f.contains("IFCARCINDEX(("), "{f}");
        assert!(f.contains("IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,"));
        assert!(f.contains("'SweptSolid'"));
        assert!(f.contains(",3.0);\n") || f.contains(",3.0);"));
        // A union beside an extrusion: the union is wrapped as a CSG solid.
        let block = Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        let both = Body::Union {
            of: vec![
                block.clone(),
                Body::cuboid([1.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
            ],
        };
        let f = file_of(&[block, both]);
        assert!(f.contains("IFCBOOLEANRESULT(.UNION.,"));
        assert!(f.contains("IFCCSGSOLID("));
        assert!(f.contains("'SolidModel'"));
        if let Some(dir) = std::env::var_os("OPO_IFC_OUT") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::write(dir.join("tube.ifc"), file_of(&[tube])).unwrap();
        }
    }

    /// The sections of a run of `n` winders (proposal 0027): a vertical rectangle of depth
    /// `h` from the axis out to length `l`, turned by `turn` degrees and raised by `rise` at
    /// each section.
    fn winder_sections(n: usize, l: f64, turn: f64, rise: f64, h: f64) -> Vec<Vec<[f64; 3]>> {
        (0..=n)
            .map(|k| {
                let (s, c) = (turn * k as f64).to_radians().sin_cos();
                let z = rise * k as f64;
                // Counter-clockwise seen along the loft.
                vec![
                    [0.0, 0.0, z + h],
                    [l * c, l * s, z + h],
                    [l * c, l * s, z],
                    [0.0, 0.0, z],
                ]
            })
            .collect()
    }

    #[test]
    fn a_step_that_ends_on_a_line_is_a_closed_advanced_brep_too() {
        // The winder step of the library stair: the soffit's top face is its floor, and its
        // last section is a line, so a face and a cap have no area and are left out.
        let (s, c) = 30.0_f64.to_radians().sin_cos();
        let mut sections = vec![
            vec![
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 0.2],
                [0.0, 0.0, 0.2],
                [0.0, 0.0, 0.0],
            ],
            vec![[c, s, 0.2], [c, s, 0.2], [0.0, 0.0, 0.2], [0.0, 0.0, 0.2]],
        ];
        if (Body::Loft {
            sections: sections.clone(),
        })
        .volume()
            < 0.0
        {
            sections.iter_mut().for_each(|r| r.reverse());
        }
        let step = Body::Loft { sections };
        assert!((step.volume() - 0.025).abs() < 1e-12);
        let f = file_of(std::slice::from_ref(&step));
        let mut uses: std::collections::BTreeMap<String, (u32, u32)> = Default::default();
        for line in f.lines().filter(|l| l.contains("IFCORIENTEDEDGE(*,*,")) {
            let rest = line.split("IFCORIENTEDEDGE(*,*,").nth(1).unwrap();
            let (edge, flag) = rest.split_once(',').unwrap();
            let e = uses.entry(edge.to_string()).or_default();
            if flag.starts_with(".T.") {
                e.0 += 1;
            } else {
                e.1 += 1;
            }
        }
        for (edge, (fwd, back)) in &uses {
            assert_eq!((*fwd, *back), (1, 1), "edge {edge}");
        }
        assert_eq!(f.matches("IFCADVANCEDFACE(").count(), 4, "{f}");
    }

    #[test]
    fn a_loft_body_is_an_advanced_brep_with_a_closed_shell() {
        // Three sections that fan out from a shared vertical edge: twisted faces, and faces
        // that collapse onto the axis.
        let loft = Body::Loft {
            sections: winder_sections(2, 1.2, 30.0, 0.2, 0.25),
        };
        assert!((loft.volume() - 0.18).abs() < 1e-12);
        let f = file_of(std::slice::from_ref(&loft));
        assert!(f.contains("IFCADVANCEDBREP(#"), "{f}");
        assert!(f.contains("'AdvancedBrep'"));
        assert!(f.contains("IFCBSPLINESURFACEWITHKNOTS(1,1,"));
        assert!(f.contains("IFCPLANE(#"));
        assert!(!f.contains("IFCTRIANGULATEDFACESET") && !f.contains("IFCFACETEDBREP"));
        // Every edge curve is walked twice, once each way: the shell is closed.
        let mut uses: std::collections::BTreeMap<String, (u32, u32)> = Default::default();
        for line in f.lines().filter(|l| l.contains("IFCORIENTEDEDGE(*,*,")) {
            let rest = line.split("IFCORIENTEDEDGE(*,*,").nth(1).unwrap();
            let (edge, flag) = rest.split_once(',').unwrap();
            let e = uses.entry(edge.to_string()).or_default();
            if flag.starts_with(".T.") {
                e.0 += 1;
            } else {
                e.1 += 1;
            }
        }
        assert!(!uses.is_empty());
        for (edge, (fwd, back)) in &uses {
            assert_eq!((*fwd, *back), (1, 1), "edge {edge}");
        }
        // Beside an extrusion it is an item of a solid model, not wrapped as a CSG solid.
        let block = Body::cuboid([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        let f = file_of(&[block, loft]);
        assert!(f.contains("'SolidModel'") && !f.contains("IFCCSGSOLID("));
    }

    #[test]
    fn a_revolution_is_a_revolved_area_solid_and_a_climbing_one_is_refused() {
        // 0.2 x 0.4 m in the xz plane, centre 4 m from the z axis, a quarter turn.
        let outer = Loop::polygon(&[
            [3.9, 0.0, -0.2],
            [4.1, 0.0, -0.2],
            [4.1, 0.0, 0.2],
            [3.9, 0.0, 0.2],
        ]);
        let rev = |rise: f64| Body::Revolution {
            outer: outer.clone(),
            holes: Vec::new(),
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise,
        };
        let f = file_of(&[rev(0.0)]);
        assert!(f.contains("IFCREVOLVEDAREASOLID("), "{f}");
        assert!(f.contains("IFCAXIS1PLACEMENT("));
        assert!(
            f.contains("1.5707963267948966);") || f.contains("1.57079632679"),
            "{f}"
        );
        assert!(f.contains("'SweptSolid'"));
        // A climbing one (a screw) is a B-rep with B-spline faces, and the file says it is
        // approximated (proposal 0054).
        let f = file_of(&[rev(3.0)]);
        assert!(f.contains("IFCADVANCEDBREP("), "{f}");
        assert!(f.contains("IFCBSPLINESURFACEWITHKNOTS("));
        assert!(f.contains("approximated by cubic B-spline faces"));
        // With a hole it is still refused.
        let hole = Loop::polygon(&[
            [3.95, 0.0, -0.1],
            [4.05, 0.0, -0.1],
            [4.05, 0.0, 0.1],
            [3.95, 0.0, 0.1],
        ]);
        let holed = Body::Revolution {
            outer: outer.clone(),
            holes: vec![hole],
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 90.0,
            rise: 3.0,
        };
        let mut w = Writer::new("test");
        let e = w.shape("#1", &[holed]).unwrap_err();
        assert!(e.0.contains("holes"), "{}", e.0);
    }

    #[test]
    fn a_profile_of_one_curve_is_that_curve_not_a_composite() {
        // An ellipse: one rational spline.
        let circle = NurbsCurve::arc([0.0, 0.0], 0.2, 0.0, std::f64::consts::TAU, 0.0);
        let ellipse = circle.mapped(&|p| [p[0] * 0.5, p[1], p[2]]);
        let f = file_of(&[Body::Extrusion {
            outer: Loop(vec![ellipse]),
            holes: Vec::new(),
            direction: [0.0, 0.0, 1.0],
        }]);
        assert!(f.contains("IFCRATIONALBSPLINECURVEWITHKNOTS("), "{f}");
        assert!(!f.contains("IFCCOMPOSITECURVE("), "{f}");
    }

    #[test]
    fn a_profile_of_lines_and_conics_is_one_closed_spline() {
        // A roof cell: two lines and a parabola between their ends. IfcOpenShell cannot read a
        // composite curve with a B-spline segment as a profile, so the loop is one curve.
        let conic = NurbsCurve {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[4.5, 0.0, 0.0], [3.6, 0.9, 0.0], [2.8, 2.8, 0.0]],
            weights: vec![1.0, 1.0, 1.0],
        };
        let outer = Loop(vec![
            NurbsCurve::line([0.0, 0.0, 0.0], [4.5, 0.0, 0.0]),
            conic,
            NurbsCurve::line([2.8, 2.8, 0.0], [0.0, 0.0, 0.0]),
        ]);
        let f = file_of(&[Body::Extrusion {
            outer,
            holes: Vec::new(),
            direction: [0.0, 0.0, 1.0],
        }]);
        assert_eq!(
            f.matches("IFCRATIONALBSPLINECURVEWITHKNOTS(").count(),
            1,
            "{f}"
        );
        assert!(!f.contains("IFCCOMPOSITECURVE("), "{f}");
        // Seven control points, the corners with the knot twice: (3,2,2,3).
        assert!(f.contains(",.T.,.F.,(3,2,2,3),("), "{f}");
    }

    #[test]
    fn reals_are_step_reals() {
        assert_eq!(real(1.0), "1.0");
        assert_eq!(real(0.5), "0.5");
        assert_eq!(real(1e-7), "1.E-7");
        assert_eq!(real(1e-13), "0.0");
        assert_eq!(real(1.5e20), "1.5E20");
        assert_eq!(real(1e20), "1.E20");
        assert_eq!(real(-2.25), "-2.25");
    }

    #[test]
    fn strings_are_escaped() {
        assert_eq!(text("it's"), "'it''s'");
        assert_eq!(text("a\\b"), "'a\\\\b'");
        assert_eq!(text("Tür"), "'T\\X2\\00FC\\X0\\r'");
    }

    #[test]
    fn global_ids_are_22_characters_and_stable() {
        let a = global_id("seed", "wall/0");
        assert_eq!(a.len(), 22);
        assert!(matches!(a.as_bytes()[0], b'0'..=b'3'));
        assert_eq!(a, global_id("seed", "wall/0"));
        assert_ne!(a, global_id("seed", "wall/1"));
        assert_ne!(a, global_id("other", "wall/0"));
    }

    #[test]
    fn quantities_take_their_entity_from_their_name() {
        let class = |n: &str| quantity_kind(n, 1.0).0;
        assert_eq!(class("Length"), "IFCQUANTITYLENGTH");
        assert_eq!(class("Perimeter"), "IFCQUANTITYLENGTH");
        assert_eq!(class("GrossFootPrintArea"), "IFCQUANTITYAREA");
        assert_eq!(class("NetVolume"), "IFCQUANTITYVOLUME");
        assert_eq!(class("GrossWeight"), "IFCQUANTITYWEIGHT");
        assert_eq!(class("NumberOfRisers"), "IFCQUANTITYCOUNT");
    }

    #[test]
    fn knots_become_runs() {
        assert_eq!(
            knot_runs(&[0.0, 0.0, 0.0, 1.5, 1.5, 3.0, 3.0, 3.0]),
            (vec![3, 2, 3], vec![0.0, 1.5, 3.0])
        );
    }

    #[test]
    fn a_polyhedron_is_a_faceted_brep_with_shared_points() {
        let p = |x: f64, y: f64, z: f64| [x, y, z];
        let faces = vec![
            vec![p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)],
            vec![p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)],
            vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)],
            vec![p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)],
            vec![p(1., 1., 0.), p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.)],
            vec![p(0., 1., 0.), p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.)],
        ]
        .into_iter()
        .map(opo_engine::PolyFace::new)
        .collect();
        let f = file_of(&[Body::FlatSolid { faces }]);
        assert_eq!(f.matches("IFCFACETEDBREP(").count(), 1, "{f}");
        assert_eq!(f.matches("IFCFACE((").count(), 6, "{f}");
        assert_eq!(f.matches("IFCPOLYLOOP(").count(), 6, "{f}");
        assert!(f.matches("IFCCARTESIANPOINT(").count() >= 8);
        assert!(f.contains("'Brep'"), "{f}");
    }

    #[test]
    fn a_face_with_a_hole_has_an_inner_bound() {
        use opo_engine::PolyFace;
        // A slab 4 x 4 x 0.2 with a hole 1 x 1 through it.
        let r = |x0: f64, y0: f64, x1: f64, y1: f64, z: f64| {
            vec![[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]]
        };
        let rev = |mut v: Vec<[f64; 3]>| {
            v.reverse();
            v
        };
        let q = |a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| vec![a, b, c, d];
        let faces = vec![
            PolyFace::new(rev(r(0., 0., 4., 4., 0.))).with_inner(r(1.5, 1.5, 2.5, 2.5, 0.)),
            PolyFace::new(r(0., 0., 4., 4., 0.2)).with_inner(rev(r(1.5, 1.5, 2.5, 2.5, 0.2))),
            PolyFace::new(q([0., 0., 0.], [4., 0., 0.], [4., 0., 0.2], [0., 0., 0.2])),
            PolyFace::new(q([4., 0., 0.], [4., 4., 0.], [4., 4., 0.2], [4., 0., 0.2])),
            PolyFace::new(q([4., 4., 0.], [0., 4., 0.], [0., 4., 0.2], [4., 4., 0.2])),
            PolyFace::new(q([0., 4., 0.], [0., 0., 0.], [0., 0., 0.2], [0., 4., 0.2])),
            PolyFace::new(q(
                [1.5, 1.5, 0.],
                [1.5, 1.5, 0.2],
                [2.5, 1.5, 0.2],
                [2.5, 1.5, 0.],
            )),
            PolyFace::new(q(
                [2.5, 1.5, 0.],
                [2.5, 1.5, 0.2],
                [2.5, 2.5, 0.2],
                [2.5, 2.5, 0.],
            )),
            PolyFace::new(q(
                [2.5, 2.5, 0.],
                [2.5, 2.5, 0.2],
                [1.5, 2.5, 0.2],
                [1.5, 2.5, 0.],
            )),
            PolyFace::new(q(
                [1.5, 2.5, 0.],
                [1.5, 2.5, 0.2],
                [1.5, 1.5, 0.2],
                [1.5, 1.5, 0.],
            )),
        ];
        let f = file_of(&[Body::FlatSolid { faces }]);
        assert_eq!(f.matches("IFCFACETEDBREP(").count(), 1, "{f}");
        assert_eq!(f.matches("IFCFACE((").count(), 10, "{f}");
        assert_eq!(f.matches("IFCFACEOUTERBOUND(").count(), 10, "{f}");
        assert_eq!(f.matches("IFCFACEBOUND(").count(), 2, "{f}");
        assert_eq!(f.matches("IFCPOLYLOOP(").count(), 12, "{f}");
    }

    #[test]
    fn the_released_polyhedron_is_still_a_faceted_brep() {
        let p = |x: f64, y: f64, z: f64| [x, y, z];
        let faces = vec![
            vec![p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)],
            vec![p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)],
            vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)],
            vec![p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)],
            vec![p(1., 1., 0.), p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.)],
            vec![p(0., 1., 0.), p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.)],
        ];
        let f = file_of(&[Body::Polyhedron { faces }]);
        assert_eq!(f.matches("IFCFACETEDBREP(").count(), 1, "{f}");
        assert_eq!(f.matches("IFCFACE((").count(), 6, "{f}");
    }

    #[test]
    fn a_pipe_tee_with_its_bore_is_exact_in_both_schemas() {
        // A run and a branch of round bars, less the bore of each: the solid is a boolean result
        // of round extrusions, and its volume is the measured one.
        let c = |s: [f64; 3], e: [f64; 3], r: f64| Body::cylinder(s, e, r).unwrap();
        let tee = Body::Difference {
            from: Box::new(Body::Union {
                of: vec![
                    c([0.0, 0.0, 0.0], [0.4, 0.0, 0.0], 0.05),
                    c([0.2, 0.0, 0.0], [0.2, 0.3, 0.0], 0.03),
                ],
            }),
            minus: vec![Body::Union {
                of: vec![
                    c([-0.01, 0.0, 0.0], [0.41, 0.0, 0.0], 0.045),
                    c([0.2, 0.0, 0.0], [0.2, 0.31, 0.0], 0.025),
                ],
            }],
        };
        assert!(tee.try_volume().unwrap().tolerance < 1e-9);
        for schema in [Schema::Ifc4, Schema::Ifc4x3] {
            let mut w = Writer::new("test");
            let o = w.point3([0.0; 3]);
            let wcs = w.add(format!("IFCAXIS2PLACEMENT3D({o},$,$)"));
            let ctx = w.add(format!(
                "IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,{wcs},$)"
            ));
            let shape = w.shape(&ctx, std::slice::from_ref(&tee)).unwrap().unwrap();
            let pl = w.add(format!("IFCLOCALPLACEMENT($,{wcs})"));
            let gid = w.gid("tee");
            w.add(format!(
                "IFCBUILDINGELEMENTPROXY({gid},$,'Tee',$,$,{pl},{shape},$,$)"
            ));
            let f = w.finish(&Options {
                schema,
                ..Options::default()
            });
            // Four round extrusions, a union in each of the two groups, one difference: nothing
            // is a mesh.
            assert_eq!(f.matches("IFCEXTRUDEDAREASOLID(").count(), 4, "{f}");
            assert_eq!(f.matches("IFCARBITRARYCLOSEDPROFILEDEF(").count(), 4, "{f}");
            assert!(
                f.contains("IFCINDEXEDPOLYCURVE(") && f.contains("IFCARCINDEX("),
                "{f}"
            );
            assert_eq!(f.matches("IFCBOOLEANRESULT(.UNION.,").count(), 2, "{f}");
            assert_eq!(
                f.matches("IFCBOOLEANRESULT(.DIFFERENCE.,").count(),
                1,
                "{f}"
            );
            assert!(!f.contains("IFCFACETEDBREP"), "{f}");
        }
    }

    #[test]
    fn a_spiral_step_is_the_screw_solid_less_a_half_space() {
        let step = opo_recipe::exact::spiral_step_check(
            [0.0, 0.0],
            0.05,
            0.8,
            0.0,
            24.0,
            0.34,
            [0.02, 0.19],
        )
        .unwrap();
        let f = file_of(&[step]);
        assert_eq!(f.matches("IFCADVANCEDBREP(").count(), 1, "{f}");
        assert_eq!(f.matches("IFCHALFSPACESOLID(").count(), 1, "{f}");
        assert!(f.contains("IFCBOOLEANRESULT(.DIFFERENCE.,"), "{f}");
        assert!(f.contains("IFCBSPLINESURFACEWITHKNOTS("), "{f}");
    }
}
