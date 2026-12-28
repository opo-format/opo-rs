# Releasing opo-rs

The crates are published on [crates.io](https://crates.io) so that applications can pin a version instead of a commit (opo-rs#71). Every crate shares one version, set in the root `Cargo.toml`.

## Versions

- Until the spec reaches 1.0, versions are `0.y.z`. A change that breaks a public API raises `y`; anything else raises `z`.
- Each release says, in its notes, which spec version (`opo-spec` commit) it passes.

## Steps

1. On a branch, run `just changelog X.Y.Z`: it turns the fragments in `changelog.d/` into the section of the new version at the top of `CHANGELOG.md` and deletes them (rules in [BREAKING-CHANGES.md](BREAKING-CHANGES.md)); read it, and add what breaks for an application and what to do if a fragment lacks it. Then set the new version in `Cargo.toml` twice: `[workspace.package] version` and the `version` of every `opo-*` entry in `[workspace.dependencies]`.
2. `just check` (it includes `just package`, which checks every crate can be packaged).
3. Merge the pull request.
4. Nothing more to do. When the pull request reaches `main`, the `Release` workflow sees a workspace version that is not on crates.io, runs `cargo publish --workspace` (Cargo publishes in dependency order), then creates the tag `vX.Y.Z` and the GitHub release with the built-in `GITHUB_TOKEN`. If the version is already on crates.io it does nothing. It reads the repository secret `CARGO_REGISTRY_TOKEN`, which the maintainer sets once under Settings > Secrets and variables > Actions. Agents never handle the token. Agents cannot push tags in their sessions, which is why the workflow does it.

A failed run can be started again from the Actions tab (`workflow_dispatch`).

Each package carries `LICENSE-MIT` and `LICENSE-APACHE`: links in every crate folder to the texts in `LICENSES/`.
