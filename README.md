# Memex in Browser — local browser memory for Chrome on Mac

Memex in Browser is an open-source Chrome extension and macOS app that helps you find web pages you have read. Save a page from Chrome, search by keyword, meaning, or image description, and reopen the original. Your personal library is stored in an encrypted database on your Mac.

[Install from source](#install-from-source) · [Latest public release](https://github.com/Two-Weeks-Team/memex-in-browser/releases/latest) · [한국어 안내](README.ko.md)

The current public release is **v0.5.0 (pre-alpha)** for Apple Silicon Macs. The Mac app is built from source. The Chrome extension is loaded in Developer mode. [v0.5.0 release notes](https://github.com/Two-Weeks-Team/memex-in-browser/releases/tag/v0.5.0)

## What can I do with Memex?

- **Find a page you remember by topic.** Search saved pages in Korean or English. If you remember a chart or a photo, try image-description search. Open the original from the result.
- **Build a personal reading wiki.** See reading topics and sources in a dashboard, generate a wiki with a source link on every sentence, and export it as Markdown.
- **Compare what YouTube recommends with what you click.** Turn recording on per Chrome profile. After seven days of observations, compare topics across visible recommendations, recommendation clicks, and videos opened from search results.
- **Use selected memories with an AI client.** Scope local MCP access for clients such as Claude Code and Codex, see what was retrieved in an exposure log, and revoke access when needed.

The small cat on the page can surface reminders grounded in your reading, such as when you last read a page. [Changelog](CHANGELOG.md) · [M3 acceptance results](docs/M3_ACCEPTANCE.md)

## Install from source

**Requirements.** An Apple Silicon Mac with at least 16 GB of memory, Google Chrome 116 or later, Xcode with Swift 6.2 or later, and Rust installed through rustup. Run setup from the macOS account you use with Memex. The commands download the toolchain, source, and pinned model files.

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

1. Open **Memex in Browser** in your home Applications folder (`~/Applications`). The installer builds and signs the Mac app, verifies and installs the local models, registers the Chrome native messaging host, and prints the extension folder.
2. In Chrome, go to `chrome://extensions`, enable **Developer mode**, select **Load unpacked**, and choose the `extension` folder printed by the installer. Repeat this step for each profile where you want Memex. The release ZIP contains the extension and WASM files and requires the Mac app and native host from the same release.
3. Open a public article you want to remember and click Memex in the Chrome toolbar. When the side panel shows a connection, choose **이 페이지 저장** (Save this page).
4. Use **기억 검색** (Search memories) for a word from the title. Open the result to check the original. After indexing, try **의미** (meaning) or **이미지 설명** (image description) in the search menu.

### Updating an installed copy

Quit Memex with **종료** (Quit) in the menu bar. Make and verify a private recovery copy of the installed app, data folder, native messaging registration, and the extension folder Chrome currently uses. Keep the existing Keychain item. The database migrates forward, so reverting to an older app requires the pre-upgrade data copy. After installing the corresponding app and extension, reload the extension in each configured Chrome profile. Its fixed key keeps the extension ID if you load it from a new folder.

## Frequently asked questions

### How is Memex different from Chrome history?

Memex stores the readable content of eligible pages you explicitly save, then indexes it for full-text and semantic search. Its optional Chrome history import keeps eligible URLs and titles. Opening a result takes you back to the original web page. [What Memex records](docs/VISION.md#what-is-recorded)

### Where does Memex store my data?

Capture, indexing, and model inference run on your Mac. The app stores saved content and its search indexes in SQLCipher and keeps the encryption key in macOS Keychain. Chrome keeps profile settings, such as hidden sites and recording preferences, in local extension storage. Setup downloads code and model files. [What is recorded and excluded](docs/VISION.md#what-is-recorded)

### Does Memex record everything I browse?

Save pages with the side panel. YouTube recording and history import are optional. Eligible saved pages can include text, thumbnails, reading time, visible areas, clicks, and page metadata. Capture rules exclude typed values, private windows, and search results pages. YouTube records keep video IDs, topics, and source categories without keeping search terms. [Capture rules and exclusions](docs/VISION.md#what-is-recorded)

### Can Claude Code or Codex read my memories?

You can enable a local MCP connection and select which records and tools it can use. AI connections start disabled. Memex shows what was read in its exposure log and asks you to confirm the payload and destination for transfers to an external AI. [MCP access and revocation checks](docs/M3_ACCEPTANCE.md)

### Can I install Memex from the Chrome Web Store?

The public v0.5.0 installation uses an unpacked extension and a local macOS build. [Install from source](#install-from-source)

## How Memex works

The Chrome extension uses shared Rust capture and URL rules compiled to WebAssembly. The Rust core stores captured pages, the FTS5 keyword index, and embeddings in one SQLCipher database. It searches vectors in memory and communicates locally over a Unix socket. The Swift macOS app runs EmbeddingGemma 2 for search and Qwen3 for the reading wiki through MLX. [Roadmap and measured baselines](docs/ROADMAP.md) · [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) · [Qwen3](https://huggingface.co/Qwen/Qwen3-0.6B)

## Uninstall

To permanently remove the app **and its local memories**, remove the extension from each Chrome profile and quit Memex through the menu bar. Leave the app and data folder in place, then run this from the source checkout. It purges the app, Memex data, the encryption key, and the native messaging registrations owned by that installation. Wiki files already exported as Markdown stay in the export folder.

```sh
scripts/uninstall.sh --purge
```

## Project and documentation

- [Project vision and the plan for shared memory](docs/VISION.md#one-memory-for-the-memex-family)
- [Roadmap and milestone verification](docs/ROADMAP.md)
- [Versioning and release plan](docs/VERSIONING.md)
- [Report an issue](https://github.com/Two-Weeks-Team/memex-in-browser/issues)
- [Apache License 2.0](LICENSE)
