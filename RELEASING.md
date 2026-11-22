# Releasing Asyar Light

1. Bump `version` in `asyar-launcher/Cargo.toml` (and the root `package.json` to match).
2. Run `pnpm check:ci` and a manual smoke test of the release build (`pnpm build`).
3. Tag and push: `git tag v<version> && git push origin v<version>`.

The `Release Launcher` workflow runs the CI matrix on Windows, builds
`asyar-launcher/target/release/asyar.exe`, and attaches it to the GitHub release as
`AsyarLight-v<version>-windows-x64.exe`. To rebuild an existing tag, run the workflow
manually with that tag.
