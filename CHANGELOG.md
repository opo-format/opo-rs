# Changelog

What changed in the public API of the crates applications use (`opo-engine`, and what it re-exports from `opo-recipe`). Newest first. Each release says what breaks for an application and what to do. Non-breaking additions are listed only where an application is likely to want them.

The rules for what is listed and when it may break are in [BREAKING-CHANGES.md](BREAKING-CHANGES.md).

For a longer walk through a move, see [upgrading-the-engine.md](https://github.com/opo-format/opo/blob/main/docs/applications/upgrading-the-engine.md) in the standard.

## Unreleased

### Breaking for applications (next release, 0.6.0)

These types are now `#[non_exhaustive]`, so that adding a field or a variant later does not break an application again. You can no longer write them out in full, and `..Default::default()` or `..Free::new(..)` after a field list does not work either (Rust refuses it for these types outside their crate). Each has a constructor and `with_*` methods that give the same result.

- `opo_ifc::Info`. **Do:** `Info::new().with_name(..).with_description(..).with_tag(..).with_key(..).with_property(..)`. Fields can still be read, and changed on a value you hold.
- `opo_ifc::Property`. **Do:** `Property::new(set, name, value)`.
- `opo_ifc::PropertyValue` and `opo_ifc::Schema` (enums). **Do:** a `match` on them needs a catch-all arm that reports the value you do not know (an error, or a message to the user); never skip it silently.
- `opo_ifc::Storey`. **Do:** `Storey::new(name, elevation)`.
- `opo_ifc::Options`. **Do:** `Options::new()` then `.with_schema()`, `.with_project()`, `.with_site()`, `.with_building()`, `.with_storey()`, `.with_context()`, `.with_storeys()`, `.with_lod()`, `.with_seed()`, `.with_timestamp()`.
- `opo_ifc::Room`. **Do:** `Room::new(outline, height)` then `.with_holes()`, `.with_elevation()`, `.with_storey()`, `.with_predefined_type()`, `.with_long_name()`, `.with_info()`.
- `opo_ifc::Wall`, `opo_ifc::Hosted`, `opo_ifc::Free`. **Do:** keep `Wall::new(..)`, `Hosted::new(..)`, `Free::new(..)` and add `.with_storey()`, `.with_join_storey()` (wall), `.with_rotation()`, `.with_height()` (free), `.with_info()`, and `Free::with_transform()` as before; replace `Free { storey: 1, ..Free::new(..) }` with `Free::new(..).with_storey(1)`.
- `opo_engine::Context`. **Do:** `Context::new()` then `.with_level_elevation()`, `.with_level_height()`, `.with_cut_height()`. It can still be read, copied, serialised and deserialised as before.
- `opo_render::PlacedObject` and `opo_render::SectionRegion`. **Do:** `PlacedObject::new(def, ev, wall, at)` and `SectionRegion::new(shape, def, material)`.
- `opo_check::Report`, `opo_check::Options`, `opo_check::compare::CompareOptions`, `opo_build::BakeReport` and `opo_build::Error` are now `#[non_exhaustive]`, so that a new report field, option or error case does not break an application again. `Report` and `BakeReport` are read, not built, and `Default` still works. **Do:** `Options::new(&resolver)` and, to check property names, `.with_ifc(&templates)`, in place of `Options { resolver, ifc }`; `CompareOptions::new().with_ignore_generator(true)` in place of the literal; a `match` on `opo_build::Error` needs a catch-all arm that reports the error (its `Display` text), never skips it.
- `opo_model` types are now `#[non_exhaustive]`, so that adding a field or a variant later does not break an application again. Structs: every struct of an object's attributes (`Object`, `Reference`, `Parameter`, `Interface`, `Limits`, `Range`, `PsetProperty`, `Layer`, `Slot`, `SlotRules`, `Rules`, `Derived`, `Check`, `RuleSet`, `RuleSetNode`, `ProvenanceEntry`, `RecipeStep`, `Representation`, `ScaleRange`, `IfcRepresentation`, `RepresentationItem`, `Derive`, `Host`, `Handle`, `Material`, `HatchRef`, `Hatch`, `LineFamily`, `Port`, `Ifc`, `QuantitySet`), and `TypeDefinition`, `ModelError`, `Issue`. They are read from files, so most applications only read them. **Do:** where you wrote one out in full, use `RepresentationItem::new(geometry)` with `.with_material()`, `.with_hatch()`, `.with_class()`, `.with_role()`, `.with_part()`, `.with_category()`; `Derive::new(from, method)` with `.with_exclude_parts()`, `.with_lod_exceptions()`, `.with_cut_height()`; `Derived::new(name, expr)` with `.with_note()`; `Interface::new(name)` with `.with_inputs()`, `.with_reports()`. For any other of these types, build it by deserialising (`serde_json::from_value`, as the files do) and change fields on the value you hold. Fields can still be read and assigned.
- `opo_model` enums that may get a variant are now `#[non_exhaustive]`: `ObjectKind`, `Archetype`, `ParameterType`, `Options`, `Step`, `LayerFunction`, `SlotType`, `ProvenanceStatus`, `Op`, `Context`, `LineClass`, `Kind`, `RepresentationSource`, `PartCategory`, `DeriveMethod`, `HandleKind`, `MaterialCategory`. **Do:** a `match` on one needs a catch-all arm that reports the value you do not know (an error or a message); never skip it silently. Left open on purpose, because a new variant is unlikely and a catch-all arm would only hide mistakes: `Severity`, `Lod`, `Visibility`, `Plane`, `ScaleMode`, `HatchKind`, `DrawingView`.

No function changed its arguments between 0.1.0 and now, and none was removed.

- Items of a derived plan drawn from above and not cut (proposal 0055). `derive.overhead_items` in a representation names items of its source; `Evaluated::plan_overhead(lod)` gives them as parts (`plan_cut` leaves them out), to be drawn whole, from above, in the overhead class. `opo_model::Derive` has a new field `overhead_items`: **do** end a struct literal with `overhead_items: None`. A plan that does not set it is drawn as before; a name that is no item is reported by validation.
- `opo scene SPEC.json --view above` (and `opo_render::floor_plan_above_svg`) draws the plan of a floor seen from above (proposal 0057): each free object's `plan_above` on its place, solid where seen through a slab's opening and dashed where a slab covers it (same hidden-line method as `split_edges_by_cover`), with the slabs' edges and the edges of their holes as seen lines. The spec needs `floor_z`; slabs are its `elements`, the free objects its `objects` without `wall` or `element`. `feature_edges` no longer reports the edge where two back-to-back faces form a zero-thickness seam inside a solid (it showed as a diagonal in square posts). Nothing changes for other drawings. `opo audit --floor SPEC.json` measures the shared space between the slabs and the objects of such a spec (slab lifted to `floor_z`), so an opening can be checked with solids, not outlines.
- `opo-ifc` (not the engine) names the solids of an object's parts: where an element has two or more named parts (a door's frame, leaf, glazing), each part is an `IfcShapeAspect` with the name of its material constituent and a representation of its own that lists the solids already in the element's one `Body`. The `Body` is unchanged; nothing is written twice; no colours. Same in IFC 4 and IFC 4.3. `ci/check_shape_aspects.py` checks the link on a written file.
- The plan of the floor an object arrives at (proposal 0057): a representation may have the context `plan_above` (ids `plan_above.low|medium|high`). `Evaluated::plan_above(lod)` gives its cut parts, cut height, symbols and texts as `PlanAbove`, and an error that names the missing representation where the object has none; `plan_cut` and the other plan calls are not affected. `opo_model::Context` has a new variant `PlanAbove`: an exhaustive `match` on it needs a new arm; `opo render --representation plan_above.medium` draws it.
- `opo-ifc` writes the void of an object placed in a slab, covering or roof (proposal 0048) as an `IfcOpeningElement` that voids the host and that the object fills, the way a door does in a wall: new `AreaHosted` and `write_scene_with_areas` (`write_scene` is unchanged). The host's `NetVolume` and `NetArea` lose what the void takes (a pocket takes volume only). `opo scene … -o file.ifc` now writes scenes with elements and objects in them instead of refusing. Nothing changes for a scene without such objects.
- `Evaluated::rcp_symbols(lod)`: the symbols of the reflected ceiling plan (proposal 0049), from the representation with the context `rcp` (ids `rcp.low|medium|high`). It is empty when the object has none; draw its plan symbols or its outline from below instead. `opo scene --view ceiling` does this.
- A derived plan may set its own cut height (proposal 0056): `derive.cut_height`, a FEEL expression in metres, instead of the view's height. `Evaluated::plan_cut_height(lod)` gives it (`None` where the plan sets none): cut `plan_cut` at it. `opo_model::Derive` has a new field `cut_height`: end a struct literal with `cut_height: None`. The renderer also draws unhatched regions of one dashed overlay item with each shared edge once, so plans of stairs with dashed steps above the cut look cleaner.
- Added and subtracted solids in a scene (proposal 0047, stage 3). A scene wall's vertical section (`SceneWall::section`, also `opo section`), its layers cut between elements (`SceneWall::cut`, with `CutPart::trimmed` set to the straight-edged pieces where the list changed a part), the volume of each layer (`SceneWall::layer_volumes`, no longer empty for a wall with an added solid: the core layer gains what is added) and the layers of a slab or roof read into a scene (no longer left whole) follow the list. `WallSection` has two new fields, `solids` and `core`. New public functions `opo_recipe::solids::{pieces, vertical_section}`, `opo_recipe::joins::union_exact` and methods on `Worked`. An object without a list gives the result it gave before. An added solid is not cut by the other elements of the scene.
- Round solids in the list (proposal 0047, stage 3). A right circular cylinder (what `Body::cylinder` writes: an extrusion of one full circle, square to its axis, no holes) is now accepted as an added or subtracted solid, and kept exact in the body. It is accepted only where its volume can be measured exactly: new `opo_recipe::exact::{Cylinder, right_cylinder, cylinder_inside_volume}`, `opo_recipe::solids::strict_volume`, `Convex::{polygon_prism, chord}`. `Body::exact_volume` now also measures a cylinder that crosses the side faces of a body (a pipe hole through a wall), where it used to return an error. Revolutions, lofts, arches, slanted or oval cylinders and round solids with holes are still refused, with a reason. A scene wall with a list gets its cut layers and `layer_volumes` from `strict_volume` (a round solid is drawn as chords in the section and plan; the volumes are exact). Objects without a list are unchanged.
- `opo-ifc` (not the engine) writes IFC 4 as well as IFC 4.3: `opo_ifc::Options` has a new field `schema` (`Schema::Ifc4x3`, the default, or `Schema::Ifc4`), so end a struct literal with `..Default::default()`; `opo exact --schema ifc4`. The two files differ only in the schema name.

## 0.5.0 (breaking)

### Fault in 0.4.0, fixed here

`Body::exact_volume` in 0.4.0 counted the shared space twice when a body that was already a difference was cut again by a cutter overlapping the first cutters (opo-rs#305). The volume came out too small, and an audit could report an overlap that does not exist. It is fixed (opo-rs#309). **Do:** move to 0.5.0 from 0.4.0 or earlier. When one of the cutters is curved and they overlap, `exact_volume` now returns an error instead of a number (as before 0.4.0's change). **Do:** handle that error, for example by measuring the body in pieces.

### Breaking for applications

- `opo_recipe::Evaluation` has a new field `warnings` (filled by `run`). **Do:** end a struct literal with `warnings: Vec::new()`. Code that only reads an `Evaluation` is not affected. Read the warnings with `Evaluated::warnings()`.

### Added

- Wall joins (no API change): a wall whose path comes back to its start (a room drawn as one wall) is now joined at the closing corner like the other corners. Before, the closing ends overlapped as square caps in plan and the engine lost that corner in 3D, so such a wall gets a correct corner and a larger volume (about 0.7 m³ for a 4 m square of three 0.1 m layers, now equal to four separate walls). It stays one wall and one solid; doors, windows and their positions along the path are unchanged. Closed arcs, and a closed path with a top line (which keeps its flat top over bends, with the existing note), are not changed in how they are cut.
- Fix (no API change): a seam line across a layer in a section, where two pieces of one layer touch (a slab split by a stair hole, the layers of a hip roof). `opo_recipe::cuts::merge_by_layer` now unites the pieces of an area in one pass after welding corners within 3 micrometres; `opo section` leaves the uniting to it, and `opo scene` draws the outline of joined walls the same way (`opo_recipe::cuts::union_welded`), so no line is left along a mitre where a wall was cut for an opening.
- `opo section` (no API change) draws a wall alone in the scene, a wall along a full circle or any arc, and a slab or other element with a curved outline: layers whose engine solid is not straight-edged are drawn with chords (96 to a curve), volumes stay exact. A wall the engine did not cut against other elements is drawn as each layer's plan area from the wall's bottom to its top. What cannot be drawn is named on stderr with the reason ("a plaster layer is left out of the section: ...").
- Fix (no API change): `opo scene` drew nothing for a wall along an arc that meets no other wall (a regression of the join change just before); it is drawn from its own path again.
- Wall joins with arcs (no API change): a wall along an arc and a straight wall now join as a T when the stem ends on the other wall's face or anywhere inside its thickness, not only on its core line (it was refused with "lies along ... not supported"). `Profile::polygons` drops points closer than a micrometre, so a joined arc wall's outline no longer has edges of a few nanometres that IfcOpenShell could not mesh.
- Added and subtracted solids (proposal 0047, stage 2). A new slot kind `solid_list` holds a list of `{op: add|subtract, solid}` entries. The engine applies the list after the recipe, to the body and to the layer solids, so the model, IFC and quantities follow the result. An entry that cannot be used (open, curved, flat, nothing left) is left out and reported: `Evaluated::warnings()` is new and a scene wall's `notes` carry the text. `opo_model::SlotType` has a new variant `SolidList` (a `match` on it without a catch-all arm needs one); `opo_recipe::exact::Body` now implements `Deserialize`. An object without a list gives the result it gave before.
- Wall joins (no change to the API): an arc end that meets a straight wall at right angles no longer fails or disagrees with the plan when the wall has a zero-thickness zone (for example no back finish); `opo_recipe::curve_join::join_all` joins every wall of a scene (arcs, tees and straight walls) and `opo scene` uses it, so two arcs end to end are drawn as the engine joins them; `opo_recipe::cuts::merge_by_layer` (and `opo_engine::merge_by_layer`) now merge by touching, never two layers of one element, so a finish that runs round a crossing's inside corner is one area. Only drawings change; solids and quantities do not.
- `opo check` now warns when an object passes a value or input to a nested object (an `instance` step or call, or `reported`) that the nested object does not declare, and suggests the closest declared name. `opo_recipe::Evaluation` has a new field `warnings` (filled by `run`); end a struct literal with `warnings: Vec::new()`.
- `AreaPlacement` and `build_scene_with_areas` (proposal 0048): an object placed in a slab, covering or roof of the scene (by its position in `others`) cuts that element by its own void, as far as the void goes: a void that stops inside makes a pocket, one that passes through makes a hole, in the element's layers, body, volumes and plan areas. The object is evaluated with the host's `Evaluated::provides` (`top`, `bottom`, `thickness`). The new objects come in `Scene::objects` after those placed in walls. `build_scene_with_elements` is unchanged.
- A hosted object's input with `from: "<name>"` is now read from the host's value of that name (`opo_recipe::host::host_for`): an input `underside` with `from: "bottom"` is `host.underside`. An input whose name is its `from`, as every wall-hosted object has, reads as before.
- `opo exact` takes `elements` and objects with `element`, `at` and `angle` (JSON output; IFC output says it is not written yet).

## 0.4.0 (breaking)

### Breaking for applications

These types are now `#[non_exhaustive]`, so that adding a field or a variant later does not break an application again: `Placement`, `Scene`, `SceneWall`, `WallSection`, `SceneObject`, `SceneElement`, `CutPart`, `DrawingItem`, `Parameter`, `SlotInfo`, `Frame`, `Anchor` and `Body`.

- You can no longer write a struct of these types out in full, or match one without `..`. **Do:** for a placement, `Placement::new(object, wall, at)` with `.with_height()`, `.with_offset()`, `.with_from()` and `.with_width()`. A value you already hold can still have its fields changed.
- A `match` on `Body` (or on `Anchor`) needs a catch-all arm. **Do:** make that arm report the part you do not know (an error, or a message to the user). Never skip it silently: the part would vanish from the model.
- `opo_ifc::Free` has a new field `transform` (a placement in 3D). **Do:** end a literal with `..Free::new(object, at)`.
- `opo_ifc::Info` has a new field `properties` (property sets the application adds to an element). **Do:** end a literal with `..Info::default()`.
- `TypeDefinition` has a new field `values: Option<Map<String, Json>>` (the type node's `opo::values`, proposal 0042). **Do:** if you write the struct out in full, add `values: None`. `TypeDefinition::from_attributes` reads it.

Upgrade once, from your pin straight to this version, not through 0.3.0.

### Added

- Layer solids (decision 0031): a representation item with `role: layer_solid` is left out of `Evaluated::model` (and so of the 3D shape and the IFC body); read it with `Evaluated::layer_parts`. `opo_render::section_svg` and `regions_section_svg` draw vertical sections with each layer hatched, and `opo section` does it for a scene of walls and slabs or roofs.

### Added (not breaking)

- Walls of another storey no longer change how walls join (opo-rs#293): the repair of gaps at corners of three or more walls is made for the walls that share height, at each height, instead of over every wall. Results change only for scenes that mix heights; one storey alone joins as before.
- Two layers of one element keep the line between them in drawings (decision 0032): `CutPart::layer` says which layer a solid belongs to, and `merge_by_layer` joins regions by material across elements but never two layers of one element (a roof layer is many solids). `merge_by_material` is unchanged. `opo scene` and `opo section` use it.
- `opo section` draws the cones of a curved roof (a revolved layer, as in roof-pitched 0.13) as small straight pieces, so each layer of a rounded corner is hatched. Only the drawing is approximate; volumes and IFC stay exact.
- `opo_ifc::Free::transform` and `Free::with_transform`: a free object with a placement in 3D, a tilt or a mirror, before its turn about the vertical (opo-rs#118).
- `SceneWall::layer_volumes`: each layer's volume, gross and net, in m³ (proposal 0021: weights by layer for layers of different length).
- IFC: a screw-shaped part (a revolve with a rise: helical handrail, spiral stringer) is written as an `IfcAdvancedBrep` with B-spline faces within about 0.01 mm of the true helix, and the file's header says so (decision 0054). Before, the whole file was refused.
- Walls with a top line, a bottom line or a top face are cut against slabs, roofs and other elements as the solid they are, not as a prism to their flat height. A gable wall under a pitched roof now ends at the roof's underside and shares no space with it. `CutPart` has a new field `trimmed` (the layer as straight-edged solids, for sections).
- `opo_ifc::Room` and `write_scene`: rooms as `IfcSpace` (floor outline with holes, height, type, long name, `Qto_SpaceBaseQuantities`), below their storey (opo-rs#242). `write_all` is unchanged.
- `Evaluated::plan_texts(lod)` and `PlanText`: the texts an object draws in its plan (a stair's `UP`/`DN`), each with its string, position, angle and height on paper in millimetres, class, role and category. `plan_symbols` still gives only curves and areas.
- `opo_ifc::Property` and `PropertyValue`: text, length (m), angle (degrees), real, integer and boolean properties in property sets of the application's choosing, on walls, hosted objects and free objects.
- Provenance for a number inside a formula and for options of a choice (proposal 0042): the type node's `opo::values` holds named constants that formulas and recipe arguments read by name; their provenance path is `values.<name>`. `parameters.<name>.options.<value>` names an option. `opo build` copies a top-level `values:` and a top-level `provenance:` map of `object.yaml` into `opo::values` and `opo::provenance`. `opo check --sources` lists every value to verify. (The `@<number>` path selectors of the first draft were never released and are gone.) New in `opo_model`: `check_provenance_path`; in `opo_check`: `provenance_names_value`.

## 0.2.0 and 0.3.0 (compared with 0.1.0)

### Breaking for applications

- `Placement` has two new fields: `from: Anchor` (where `at` is measured from: the start, the end or a drawn vertex) and `width: Option<f64>` (the chord of an opening in a wall along an arc). **Do:** build it with `Placement::new(object, wall, at)` and set the fields you use.
- `Scene` has a new field `elements`; `SceneWall` has new fields `cut`, `section` and `notes`. **Do:** match with `..`.
- `Body` has new variants `Revolution`, `Loft` and `Face`. **Do:** add an arm for each; do not drop an unknown variant silently.

### Added

- `build_scene_with_joins` (a join kind per wall end) and `build_scene_with_elements` (slabs, columns and the like cut against the walls).
- `SceneWall::section(at)`, `Evaluated::chord`, `Evaluated::provides_at`.
- `Body::volume`, `is_face`, `face_area`, `face_normal`, `surface_area`; `Part::kind`, `area`, `normal`, `volume`.
- Exact sweeps along lines and arcs, revolves with a rise, lofts through two or more sections, flat faces as parts.

## 0.1.0

First release on crates.io.
