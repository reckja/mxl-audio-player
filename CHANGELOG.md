# Changelog

All notable changes are listed here. The release text is taken from the section of the tag.

## [Unreleased]

### Added
- Engine core: audio thread on the TAI block clock, outputs, cues with layers started at one common sample index, MXL flow writer, WAV decoding.
- Settings from environment and JSON file (exit 78, 75), NMOS node (IS-04, IS-05 for MXL) via the `mxl-nmos` crate, Apply of outputs at run time, `/livez`, `/readyz`, `/metrics`, clean shutdown (exit 143).
- Timecode display in the web UI (specification).
- Repository scaffold: licence, specification, agent rules, CI and release workflows, container build.
