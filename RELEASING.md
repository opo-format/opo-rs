# Releasing opo-rs

The crates are published on [crates.io](https://crates.io) so that applications can pin a version instead of a commit (opo-rs#71). Every crate shares one version, set in the root `Cargo.toml`.

## Versions

- Until the spec reaches 1.0, versions are `0.y.z`. A change that breaks a public API raises `y`; anything else raises `z`.
- Each release says, in its notes, which spec version (`opo-spec` commit) it passes.

## Steps

1. On a branch, set the new version in `Cargo.toml` twice: `[workspace.package] version` and the `version` of every `opo-*` entry in `[workspace.dependencies]`.
2. `just check` (it includes `just package`, which checks every crate can be packaged).
3. Merge the pull request.
4. Tag the merged commit `vX.Y.Z` and push the tag. The `Release` workflow checks that the tag matches the workspace version, then runs `cargo publish --workspace` (Cargo publishes the crates in dependency order). It reads the repository secret `CARGO_REGISTRY_TOKEN`, which the maintainer sets once under Settings > Secrets and variables > Actions. Agents never handle the token.

Each package carries `LICENSE-MIT` and `LICENSE-APACHE`: links in every crate folder to the texts in `LICENSES/`.
