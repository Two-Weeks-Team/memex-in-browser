# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow the [versioning plan](docs/VERSIONING.md).

## Unreleased

### Added

- Vision, roadmap with stage exit criteria, and versioning plan.
- First stored project decision, project status and the planned shared project and family memory stages.

## [0.5.0] - 2026-12-05

- Allow chosen AI clients to read a scoped part of personal memory through MCP. Keep a local exposure log and confirm the exact payload and destination for external transfers and hand-offs.
- Open, scroll to, or highlight source evidence in Chrome through explicit controls in the extension.
- Run an approved validation plan against an isolated installation and retain its status, results, evidence references and a next action in Memex. Preserve the run journal when the app restarts.
- Add the scoped grants, exposure log and validation journal tables to the encrypted local database.

[M3 acceptance and evidence](docs/M3_ACCEPTANCE.md)

## [0.4.0] - 2026-12-04

- Build and install the Mac app and Chrome native host with one source setup command. An Apple Development identity or an ad hoc signature can be used.
- Remove the app, owned host registrations, data directory and Keychain key through the source checkout’s uninstall command.
- Document installation, first memory, Chrome profile setup, extension-folder relocation, local storage and the network measurement.

## [0.3.0] - 2026-12-04

- Show reading topics and their sources, visit dates and Chrome profile shares.
- Build a source-linked reading wiki with local Qwen3. The side panel displays it and exports Markdown.
- Compare visible YouTube recommendations, which ones you click, and videos opened from search results after seven days.
- Use the Rust core and native messaging relay, shared Rust capture rules in Chrome WASM, and Swift MLX for local model inference.
- Open the SQLCipher database from 0.2.0 with the existing Keychain key. The app keeps saved sources and reindexes their vectors for the new local model runner. Installations upgrading directly from 0.1.0 also keep their original speech history.
- Register the native Chrome host with the bundled relay. Registrations for the same data folder can migrate from the previous host.

## [0.2.0] - 2026-12-04

- Save and reopen pages across Chrome profiles. Search in Korean or English by keyword, meaning or image description.
- Store page content, thumbnails, search data and new speech records in one local database encrypted with a Keychain-backed key.
- Import eligible Chrome history URLs and titles after granting permission. Delete saved pages and their search data from the side panel.
- Use saved readings as evidence for revisit and related-page speech.
- Check ownership once while restoring interrupted native-host installs.

## [0.1.0] - 2026-12-04

M1 "Soul": the cat, the core on this Mac and the speech rules in `soul.md`. The exit-criteria evidence is in [docs/M1_ACCEPTANCE.md](docs/M1_ACCEPTANCE.md).

### Not supported

- **Data folders made by development builds before 0.1.0 are not supported.** 0.1.0 is the first release, so it has no migration from earlier builds (their speech log, for example, keys duplicates differently). Preserve any existing data folder and leave it available for recovery. If it came from an earlier development build, quit Chrome and the Memex app and stop any core started manually. Move the older folder to a backup location before opening the new app. `mib paths` reports the app's data folder. The default is `~/Library/Application Support/MemexInBrowser`.
