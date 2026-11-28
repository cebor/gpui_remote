# Releasing

gpui_remote is distributed through git only (`publish = false`): a release
is a tag that `cargo install --git ... --tag vX.Y.Z` and app dependencies can
pin. Nothing goes to crates.io.

1. Run the gate on `main` (AGENTS.md).
2. Bump the version, the same in all five places (`tests/version.rs`
   checks them):
   - `Cargo.toml` `version` (then `cargo check` to update `Cargo.lock`);
   - `plugin/.claude-plugin/plugin.json` `version`;
   - `plugin/package.json` `version`;
   - `.claude-plugin/marketplace.json` `plugins[0].version`;
   - `plugin/skills/gpui-design/SKILL.md` frontmatter `version`.
3. In `CHANGELOG.md`, rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`,
   add a new empty `## [Unreleased]` above it and the link reference
   `[X.Y.Z]: https://github.com/cebor/gpui_remote/releases/tag/vX.Y.Z` at the
   bottom. `scripts/release-notes.sh X.Y.Z` must print the section.
4. Commit (`chore(release): X.Y.Z`), tag and push:

   ```sh
   git tag -a vX.Y.Z -m vX.Y.Z
   git push origin main vX.Y.Z
   ```

5. Optionally create a GitHub release from the tag with the output of
   `scripts/release-notes.sh X.Y.Z` as its notes.
