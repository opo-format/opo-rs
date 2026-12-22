# Changelog

What changed in the public API of the crates applications use (`opo-engine`, and what it re-exports from `opo-recipe`). Newest first. Each release says what breaks for an application and what to do. Non-breaking additions are listed only where an application is likely to want them.

The rules for what is listed and when it may break are in [BREAKING-CHANGES.md](BREAKING-CHANGES.md).

For a longer walk through a move, see [upgrading-the-engine.md](https://github.com/opo-format/opo/blob/main/docs/applications/upgrading-the-engine.md) in the standard.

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
