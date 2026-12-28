# Breaking changes to the engine API

Applications pin an `opo-rs` version or commit. This page says what the project promises about changes they can see, and what a contributor must do when a change breaks them. The list of what broke is [CHANGELOG.md](CHANGELOG.md).

## What counts as the public API

Everything an application can name from `opo-engine`, and what it re-exports from `opo-recipe`, `opo-model` and `opo-feel`. Also the command-line flags and exit codes of `opo`. Items marked `#[doc(hidden)]` and the other crates' internals are not.

## What breaks an application

- Removing or renaming a public item, or changing a signature.
- Adding a field to a struct, or a variant to an enum, that an application can write out in full or match on without a catch-all (until such types are `#[non_exhaustive]`).
- Changing what an existing function returns for the same input (a different number, a different order, an error where there was a value).

Adding a function, a new type, or a new optional behaviour does not break.

## Rules while the version is 0.x

1. A breaking change is allowed in a minor release (0.3 to 0.4). A patch release (0.3.0 to 0.3.1) never breaks.
2. Prefer a change that does not break: add a new function beside the old one, and keep the old one working.
3. If a change breaks, the same pull request adds a file `changelog.d/<topic>.md` that starts `**Breaking for applications.**` (see [changelog.d/README.md](changelog.d/README.md)); the release gathers it into the section of its version, first. The text says what changed and what to do.
4. A silent change of behaviour is also listed, even if the signature is the same.
5. The pull request title uses `feat(scope)!:` or `fix(scope)!:`, and the description starts with "Breaking:".
6. Where it is cheap, keep the old item for one minor release marked `#[deprecated]` with the new name in the note, and list it under **Deprecated**.
7. An application must not drop an unknown enum variant silently. The changelog says so each time an enum gains a variant.

## Releasing

The person who raises the version (see [RELEASING.md](RELEASING.md)) renames "Unreleased" to the version and date, and checks that every breaking pull request since the last release has its line.

## From 1.0

A breaking change needs a major version. Public structs and enums that may grow are `#[non_exhaustive]`.

## Types that may grow

The types applications read (`Scene`, `SceneWall`, `Placement`, `Body` and others, 0.4.0) and the types applications build for the IFC writer and the plan and section drawings (`opo_ifc::Info`, `Room`, `Options`, `Free`, `Wall`, `Hosted`, `Storey`, `Property`, `opo_engine::Context`, `opo_render::PlacedObject`, `SectionRegion`) are `#[non_exhaustive]`. A type of that kind has a constructor and `with_*` methods; add them in the same pull request as the type.
