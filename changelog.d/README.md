# Changelog fragments

A pull request that changes what an application can see adds **one small file here**, instead
of editing `CHANGELOG.md`. Two pull requests then never conflict in the changelog, and the
release no longer restarts its checks when another pull request merges. Nobody edits
`CHANGELOG.md` by hand: `just changelog VERSION` writes it at release time.

## What to write
A file named `<short-topic>.md`, for example `audit-lines.md`, holding the entry exactly as it
should stand in `CHANGELOG.md`: a paragraph or a bullet list, starting with `**` or `- `.
Say what an application will notice and, for a break, what to do (rules in
[BREAKING-CHANGES.md](../BREAKING-CHANGES.md)). Put a break in a fragment whose text starts
`**Breaking for applications.**`.

## Releasing
The pull request that raises the version runs `just changelog X.Y.Z`: it writes a
`## X.Y.Z` section at the top of `CHANGELOG.md` from all fragments (sorted by file name, a
break first) and deletes them. `.github/workflows/release.yml` then uses that section as the
text of the GitHub release. `just changelog-check` (part of `just check`) only checks the
shape of each fragment.
