# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.1] - 2026-12-20

### Changed

- Releases are published to crates.io by the release workflow (Trusted
  Publishing). No changes to the library, the binary or the skill.

## [0.1.0] - 2026-12-20

### Added

- Initial release: port of iced_remote to GPUI. Headless host on gpui's
  Linux platform with the wgpu renderer, the full control protocol (input,
  accessibility-tree inventory and targets, waits, screenshots, recording,
  windows, clipboard, appearance), the `gpui-remote` binary (`ctl`, `sheet`,
  `install`, `help`) and the `gpui-design` skill. Built on gpui 0.3 from
  crates.io and published there.

[Unreleased]: https://github.com/cebor/gpui_remote/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/cebor/gpui_remote/releases/tag/v0.1.1
[0.1.0]: https://github.com/cebor/gpui_remote/releases/tag/v0.1.0
