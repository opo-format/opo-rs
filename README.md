# opo-rs

Rust reference implementation and command-line tool for the [OPO format](https://github.com/opo-format/opo) (Open Parametric Object).

> Status: phase 3 of [opo/docs/migration.md](https://github.com/opo-format/opo/blob/main/docs/migration.md). `opo-feel`, `opo-model`, `opo-ifcx` and `opo-recipe` pass the conformance suite; `opo check`, `opo bake`, `opo pack`, `opo unpack`, `opo render`, `opo build` (YAML sources) and `opo export` work; the class template generator is next.

Crates:

| Crate | Does |
|---|---|
| `opo-feel` | FEEL-subset evaluator (formulas) |
| `opo-model` | Types for every `opo::` attribute |
| `opo-ifcx` | Read, write and compose IFCX documents and layers |
| `opo-recipe` | Geometry kernel that runs recipes |
| `opo-source` | Read, compile and export the YAML sources of objects (proposal 0002); generate class templates (`opo generate`) |
| `opo-build` | Bake fallback geometry; pack and unpack `.opo` packages |
| `opo-check` | Validate objects |
| `opo-render` | Previews, plans and sections with hatches |
| `opo-engine` | The engine for applications: load and evaluate objects, exact geometry, drawing symbols, wall joins and openings |
| `opo-ifc` | Write scenes as IFC 4.3 (STEP) files |
| `opo-cli` | The `opo` command |

Every crate must pass the conformance suite of the spec version it supports.

## Building and testing

You need stable Rust and [`just`](https://github.com/casey/just).

```sh
git clone --recurse-submodules https://github.com/opo-format/opo-rs
cd opo-rs
just check        # format, clippy (warnings are errors), tests, conformance
```

The standard repository is pinned as the submodule `opo-spec`; the conformance suite is read from it. To move to a newer spec version: `just pin-spec <commit>`, then `just check`, then commit `opo-spec`. Set `OPO_SPEC_DIR` to test against another checkout.

How a version is published on crates.io: [RELEASING.md](RELEASING.md).

Licence: MIT OR Apache-2.0, at your option.
