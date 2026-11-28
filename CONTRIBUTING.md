# Contributing

Issues and pull requests are welcome at
https://github.com/cebor/gpui_remote. Contributions are dual licensed as
stated in the [License](README.md#license) section of the README.

## Setup

- Linux, Rust 1.100 or newer (`rust-version` in `Cargo.toml`).
- The development packages of gpui's Linux platform (see the README's
  Development section) and, for the smoke test, `mesa-vulkan-drivers` and
  `fonts-dejavu-core`.
- `git config core.hooksPath .githooks` enables the rustfmt pre-commit hook.

## Before a pull request

Run the gate:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/smoke.sh
cargo deny --log-level error check
```

- A new or changed command or reply extends `scripts/smoke.sh`.
- Test UI headless (the app's `--headless --control` mode), never by driving
  the desktop.

## Commits

`type(scope): summary`, one line, max 60 chars, imperative. Types: feat, fix,
docs, chore, refactor, test, style, perf.

## Changelog

Every user-visible change gets an entry in `CHANGELOG.md` under
`## [Unreleased]`, in `### Added`, `### Changed` or `### Fixed`
([Keep a Changelog](https://keepachangelog.com/)). The CHANGELOG section
becomes the release notes.

## Releases

Pull requests do not bump versions. Maintainers release by
[`RELEASING.md`](RELEASING.md): a pushed `vX.Y.Z` tag.
