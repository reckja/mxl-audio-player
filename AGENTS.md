# Rules for the coding agent

Read `SPECIFICATION.md` first. It is normative. If it is unclear or contradicts itself, ask the owner before writing code.

## Language and tools
- Rust (stable). The MXL C API is bound via FFI. Pin MXL to commit `218ddaa0a08c12ffe75fc475ae65aa3d9eef16d7`.
- Code, comments, commit messages, README: English. Short, simple sentences.

## Build and test
- `cargo fmt --all -- --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test --all`
- `docker build -f docker/Dockerfile .`

## Workflow
- No push to `main`, no force-push, no deleting or moving tags. Every change goes through a branch and a pull request.
- Merge only with green CI. No tag or release without the owner's explicit OK.
- Small pull requests, one topic each. Describe what, why, how tested, what not tested.
- A change to behaviour, settings, ports, metrics or API needs, in the same PR: a test, README, `CHANGELOG.md` (`Unreleased`) and, if it deviates from the specification, a numbered entry in `IMPLEMENTATION_PLAN.md`.
- Keep the table V1 to V14 in `IMPLEMENTATION_PLAN.md` up to date.

## Never in the repository
- Passwords, tokens, keys, private certificates, even in tests or examples.
- Host names, IP addresses, node names, ticket numbers or person names of a real installation. Examples only with `example.com` and `192.0.2.0/24`.
- Audio files without a clear free licence. Tests generate their own signals (sine, noise, clicks).
- Code from GPL projects (Audacity and others). Third-party code only with a fitting licence and an entry in `THIRD_PARTY_NOTICES.md`.

## UI design
- UI changes follow `docs/DESIGN.md` (tokens in the style of [audio/ui](https://www.audio-ui.dev); ideas only, no copied code). Check light and dark, English and German.

## Audio thread
- No allocation, no locks, no file or network access, no logging in the audio thread.
- The engine is its own service and keeps playing without the web UI.

## Do not invent values
Ports, labels, metric names, flow formats and defaults come from the specification or the owner. Mark unknown names `TODO_` and ask.

## Report to the owner after each step
What changed (PR link), which tests ran and the result, what was not tested and why, open questions.
