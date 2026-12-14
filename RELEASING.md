# Releasing opo-rs

The crates are published on [crates.io](https://crates.io) so that applications can pin a version instead of a commit (opo-rs#71). Every crate shares one version, set in the root `Cargo.toml`.

## Versions

- Until the spec reaches 1.0, versions are `0.y.z`. A change that breaks a public API raises `y`; anything else raises `z`.
- Each release says, in its notes, which spec version (`opo-spec` commit) it passes.

## Steps

1. On a branch, set the new version in `Cargo.toml` twice: `[workspace.package] version` and the `version` of every `opo-*` entry in `[workspace.dependencies]`.
2. `just check` (it includes `just package`, which checks every crate can be packaged).
3. Merge the pull request.
4. The maintainer publishes from an up-to-date `main`, with their own crates.io token (agents never handle tokens):

   ```sh
   cargo publish --workspace
   ```

   Cargo publishes the crates in dependency order.
5. Tag the commit `vX.Y.Z` and push the tag.

Each package carries `LICENSE-MIT` and `LICENSE-APACHE`: links in every crate folder to the texts in `LICENSES/`.
