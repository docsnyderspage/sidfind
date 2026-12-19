# Releasing (maintainers)

Binaries are built by GitHub Actions (`.github/workflows/`). The CI workflow builds and tests on Linux, macOS and
Windows for every push and pull request. To publish a release, bump `version` in `Cargo.toml`, commit, then push a
matching tag:

```sh
git tag v0.1.0
git push origin v0.1.0
```

The release workflow tests and builds all platforms and creates the GitHub release with the archives and
`SHA256SUMS.txt`. It refuses to publish if the tag does not match the version in `Cargo.toml` (`v0.1.0` or `v0.1.0-rc1` for version 0.1.0). A tag with a suffix, such as
`v0.1.0-rc1`, is published as a pre-release.
