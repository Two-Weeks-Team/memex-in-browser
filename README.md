# Memex in Browser

[한국어](README.ko.md)

A personal memory of what you read in Chrome, stored on your Mac. A small cat in the corner of the page tells you when that memory is relevant. Later stages let people and their AI collaborators save selected records in [one shared memory](docs/VISION.md#one-memory-for-the-memex-family).

> **Status: pre-alpha.** M3 (0.5.0) adds scoped MCP access, confirmed Chrome actions and local validation runs. See the [M3 acceptance record](docs/M3_ACCEPTANCE.md).

## Features

- **Find pages again by meaning**, across all your Chrome profiles, in Korean and English.
- **Write a wiki about you** from the pages you spent time on, with a source link on every sentence.
- **Record your YouTube feed**: after a week, compare topics from feed impressions, recommendations you clicked, and videos you opened from search results. Memex stores the source category and video topic.
- **Speak only with evidence**: "You read this page 5 days ago in your 'Work' profile, for 12 minutes." No praise, no tips, no small talk.

Besides page text, it records clicks, which parts of a page were on screen and for how long, images you saw, and page features such as page type and price. Typed text, search results pages and search suggestions are excluded, along with mouse movement and screen recordings. The full list is in [what is recorded](docs/VISION.md#what-is-recorded).

## How it is built

- A **Chrome extension** draws the cat and captures pages.
- A **Mac app** runs [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) for search and [Qwen3](https://huggingface.co/Qwen/Qwen3-0.6B) for the wiki with Swift MLX. The Rust core owns the database. Chrome uses the same Rust URL and capture rules compiled to WebAssembly. Captured pages, the FTS5 keyword index, and embeddings share one SQLCipher database. The core searches vectors in memory and accepts connections over a Unix socket.
- The personal memory pipeline runs on the Mac. The optional MCP connection grants only selected records and tools. Transfers to external AIs require confirmation of the payload and destination.

Requirements: an Apple Silicon Mac with 16 GB of memory or more, and Google Chrome.

## Reading dashboard

Save a reading from the side panel, then open the dashboard to see the topic, its sources and visits by date and profile. Select a topic to generate a wiki on this Mac. Local embedding and language models screen sources for health and finance before the wiki selects sentences. Each sentence quotes a saved source and links back to it. You can export the wiki as Markdown.

Turn on YouTube recording in the dashboard for each Chrome profile you want to include. The dashboard can also delete that profile’s YouTube records. The YouTube comparison counts visible recommendations, clicks on those recommendations and video clicks from YouTube search results. It opens after seven days of observations. Memex stores the video ID, broad topic, source category, time and Chrome profile for each event. Recommendation clicks also carry the ID of the matching impression. Search terms stay out of these records.

## Install from source

Use an Apple Silicon Mac with at least 16 GB of memory, Google Chrome, Xcode with Swift 6.2 or later and the Metal Toolchain, and Rust installed through rustup.

Run these commands from the macOS account that will use Memex. If Memex is already running, choose **종료** from its Mac menu bar before upgrading. Make a private, verified recovery copy of the installed app, its data folder, the native messaging host registration and the registered Chrome extension folder. Keep the existing Keychain item in place. Database migrations are forward-only, so an older app needs the pre-upgrade data copy.

```sh
xcodebuild -downloadComponent MetalToolchain
xcrun metal --version
rustup toolchain install 1.100.0 --profile minimal --target wasm32-unknown-unknown
export RUSTUP_TOOLCHAIN=1.100.0
export PATH="$HOME/.cargo/bin:$PATH"
cargo install --locked wasm-bindgen-cli --version 0.2.130
git clone --branch v0.5.0 https://github.com/Two-Weeks-Team/memex-in-browser.git
cd memex-in-browser
scripts/install.sh
```

The script builds and signs the Mac app, verifies and installs the pinned local models, registers Chrome’s native messaging host, and prints the extension folder. Your app is in `~/Applications/Memex in Browser.app`. Local signing works with an Apple Development identity or an ad hoc signature.

1. In Chrome, open `chrome://extensions` and turn on Developer mode. Choose **Load unpacked** and select the `extension` folder printed by the installer.
2. On a page you want to remember, click Memex in the toolbar. When the side panel says it is connected, select **이 페이지 저장**.
3. Enter a keyword in **기억 검색** and select the result’s title to open the original. You can also use meaning and image-description search after indexing.

Save pages explicitly from the side panel. Repeat the extension step in each Chrome profile you use. If you move the extension folder, load it again from the new path. Its fixed key keeps the Chrome extension ID.

## Data and network use

The local SQLCipher database stores eligible page URLs, titles, text, image thumbnails, reading times and visible regions, eligible clicks, page type, language and price. It also stores Chrome profile IDs and names, optional history URLs and titles, local search indexes and embeddings, grounded speech history, wiki excerpts and their sources, and opted-in YouTube event metadata. Reading topics and profile totals are computed from the saved observations. The database key is in the macOS Keychain.

The app’s data folder also holds its settings, device ID, native host configuration and diagnostic relay log. Chrome keeps the profile name, hidden-site settings and optional recording choices in local extension storage. Typed values, YouTube search terms, excluded destinations and screenshots stay outside the capture records.

Source build and model setup fetch code and pinned model files. Capture, indexing and inference run on the Mac. M2a observed zero outbound connections or DNS calls in the exercised Python core paths while saving and indexing synthetic data, restarting, searching and deleting. The audit recorded two ephemeral IPv6 loopback binds. The measurement covered that workload and the Python audit hooks. [M2a acceptance and measurement scope](https://github.com/Two-Weeks-Team/memex-in-browser/pull/4)

## Uninstall

Remove the extension from each Chrome profile under `chrome://extensions`. Choose **종료** from the Mac menu bar app. Leave the app and its data folder in place, then run this from the source checkout:

```sh
scripts/uninstall.sh --purge
```

This removes the installed app, the Memex data folder, its Keychain item, and the native messaging registrations owned by that installation. Exported Markdown lives in the folder you chose when exporting.

## Documents

- [Vision](docs/VISION.md): what it is, principles, what is recorded, what is out of scope
- [Roadmap](docs/ROADMAP.md): stages, exit criteria and the measurements so far
- [Versioning and release plan](docs/VERSIONING.md): versions, branches, pull requests, releases
- [Changelog](CHANGELOG.md)

## License

[Apache License 2.0](LICENSE)
