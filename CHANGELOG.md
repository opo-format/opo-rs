# Changelog

What changed in the public API of the crates applications use (`opo-engine`, and what it re-exports from `opo-recipe`). Newest first. Each release says what breaks for an application and what to do. Non-breaking additions are listed only where an application is likely to want them.

The rules for what is listed and when it may break are in [BREAKING-CHANGES.md](BREAKING-CHANGES.md).

For a longer walk through a move, see [upgrading-the-engine.md](https://github.com/opo-format/opo/blob/main/docs/applications/upgrading-the-engine.md) in the standard.

## Unreleased (the next version raises `y`: breaking)

### Breaking for applications

These types are now `#[non_exhaustive]`, so that adding a field or a variant later does not break an application again: `Placement`, `Scene`, `SceneWall`, `WallSection`, `SceneObject`, `SceneElement`, `CutPart`, `DrawingItem`, `Parameter`, `SlotInfo`, `Frame`, `Anchor` and `Body`.

- You can no longer write a struct of these types out in full, or match one without `..`. **Do:** for a placement, `Placement::new(object, wall, at)` with `.with_height()`, `.with_offset()`, `.with_from()` and `.with_width()`. A value you already hold can still have its fields changed.
- A `match` on `Body` (or on `Anchor`) needs a catch-all arm. **Do:** make that arm report the part you do not know (an error, or a message to the user). Never skip it silently: the part would vanish from the model.
- `opo_ifc::Info` has a new field `properties` (property sets the application adds to an element). **Do:** end a literal with `..Info::default()`.

Upgrade once, from your pin straight to this version, not through 0.3.0.

### Added

- Layer solids (decision 0031): a representation item with `role: layer_solid` is left out of `Evaluated::model` (and so of the 3D shape and the IFC body); read it with `Evaluated::layer_parts`. `opo_render::section_svg` and `regions_section_svg` draw vertical sections with each layer hatched, and `opo section` does it for a scene of walls and slabs or roofs.

### Added (not breaking)

- `opo_ifc::Room` and `write_scene`: rooms as `IfcSpace` (floor outline with holes, height, type, long name, `Qto_SpaceBaseQuantities`), below their storey (opo-rs#242). `write_all` is unchanged.
- `opo_ifc::Property` and `PropertyValue`: text, length (m), angle (degrees), real, integer and boolean properties in property sets of the application's choosing, on walls, hosted objects and free objects.
- Provenance for numbers inside formulas and for options of a choice (proposal 0042): `opo::provenance` paths may end in `@<number>` or `@<number>#<n>`, and `parameters.<name>.options.<value>` names an option. New in `opo_model`: `split_provenance_path`, `numeric_literals`, `LiteralSelector`; in `opo_check`: `provenance_names_value`. `opo build` copies a top-level `provenance:` map of `object.yaml` into `opo::provenance`. `opo check --sources` lists every value to verify.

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
