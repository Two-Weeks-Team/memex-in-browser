# Roadmap

The stages build from the cat's behaviour and personal memory to AI access, voice, and shared memory. A stage starts after the previous stage meets its exit criteria. The roadmap has no dates. Performance targets come from measurements. Each release stage ships as one pull request and one minor version ([versioning](VERSIONING.md)). Track release stages with [GitHub milestones](https://github.com/Two-Weeks-Team/memex-in-browser/milestones). We already store project decisions in the repository, starting with [decision 0001](decisions/0001-store-project-memory.md).

| Stage | Version | Status |
|---|---|---|
| M0 Measurements | none | Text, index and image baselines complete. |
| M1 Soul | 0.1.0 | [Released](https://github.com/Two-Weeks-Team/memex-in-browser/releases/tag/v0.1.0). Isolated and usual Chrome checks passed. |
| M2a Memory: capture and search | 0.2.0 | [Released](https://github.com/Two-Weeks-Team/memex-in-browser/releases/tag/v0.2.0). Usual Chrome first-memory check passed. |
| M2b Memory: wiki, feed record, dashboard | 0.3.0 | [Released](https://github.com/Two-Weeks-Team/memex-in-browser/releases/tag/v0.3.0). |
| M2c First installable release | 0.4.0 | [Released](https://github.com/Two-Weeks-Team/memex-in-browser/releases/tag/v0.4.0). |
| M3 Harness | 0.5.0 | [Local acceptance recorded](M3_ACCEPTANCE.md). [Milestone](https://github.com/Two-Weeks-Team/memex-in-browser/milestone/5) · [Public releases](https://github.com/Two-Weeks-Team/memex-in-browser/releases). |
| M4 Voice | 0.6.0 | Planned |
| M5a Shared project memory | 0.7.0 | Planned |
| M5b Family memory | 0.8.0 | Planned |

## How each stage is verified

For each exit criterion, record the commit, environment, test data, reproduction steps, expected and observed results, and a link to the evidence in the stage pull request. Record the outcome as passed, failed, or pending. Use fixed synthetic data and isolated artifacts for automated checks. For product acceptance, the participant uses their usual macOS account and Chrome with pages they choose. Record the candidate, outcomes and approved aggregate results. Browsing text, private URLs, queries and profile details stay with the participant.

Run automated checks in CI where possible. Carry out acceptance checks that depend on Chrome permission dialogs, app signing, or real use in the stated environment. Acceptance evidence must identify the exact commit to be merged. A pending acceptance check keeps the stage open. Release after the merged commit also passes CI on `main`.

## Architecture in one picture

```
Chrome profile A ─ extension ─┐
Chrome profile B ─ extension ─┼─ native messaging ─▶ relay (one per profile, started by Chrome)
Chrome profile C ─ extension ─┘                         │ Unix socket (mode 0600)
                                                        ▼
                                          Mac app core (one process)
                                            ├ soul.md
                                            ├ SQLCipher: captured memory, FTS5, embeddings, profiles, speech log
                                            ├ EmbeddingGemma 2 (MLX, text + image encoders)
                                            ├ speech arbiter (the only place that decides to speak)
                                            └ MCP server (harness stage, off by default)
                                          Swift UI: menu bar, settings, soul editor
```

- The core opens the encrypted store and scores normalized vectors in memory. Captured content, its search data and evidence-linked speech share the same Keychain key. The first successful migration imports existing M1 profiles and speech rows and leaves the original database available for rollback. Qdrant Edge provides the M0 comparison baseline.
- The personal memory core opens no TCP port. M5b defines how shared records move between members.
- The extension draws the cat in a shadow DOM at the bottom right of the page and uses the Chrome side panel for search and the speech log.

## M0 Measurements

Throwaway tests on an Apple M1 Max with 64 GB, macOS 27.2, using 120 hand-written documents (60 Korean, 60 English) and no user data.

| Item | Result |
|---|---|
| EmbeddingGemma 2, text encoder only (MLX 8-bit) | 274.7 MB of weights, 0.15 s load with a warm file cache |
| Embedding speed | about 34 ms for a 300-token document, 210 ms for 2,000 tokens (batch 1) |
| Memory | 11–12 GB peak footprint without an MLX cache limit; about 2.0 GB with `mx.set_cache_limit(0)`, same speed |
| Retrieval quality, recall@5 at 768 dims | Korean→Korean 1.00, Korean→English 1.00, English→Korean 1.00 (small set) |
| Truncated to 256 dims | recall@5 0.975 |
| Qdrant Edge 0.9.0, 200,000 vectors of 256 dims | 3.65 s to insert, 5.3 ms exact search, about 292 MB on disk |
| Second process opening the same shard | fails immediately |
| Qdrant Edge BM25 on Korean keyword queries | 4 of 10 |
| SQLite FTS5 on the same queries (trigram, or unicode61 + prefix) | 10 of 10 |
| Mixing BM25 into vector search (RRF) | recall@1 dropped from 0.900 to 0.450, so the two searches stay separate |

The image pilot used a 70-token image budget, 256-pixel JPEG thumbnails and 256-dimensional vectors. All 6 distinct image-description queries found their class in the top five among 26 public fixture photos. Encoding the 26 thumbnails took 2.69 seconds after model load. Thumbnails ranged from 4,550 to 16,395 bytes. The process peaked at 1.57 GB RSS. The M2a image acceptance target is 17 of 20 distinct queries (recall@5 ≥ 0.85), using the other query classes and different photos.

**Verification.** Keep the corpus and queries, expected matches, tool and model versions, dimensionality, cache settings, and raw timing and memory output with each run. Reproduce the text and index baselines on the same inputs. Record the image measurements and the resulting search target before checking M2a criterion 12.

## M1 Soul — 0.1.0

**Scope.** Mac app skeleton (core and menu bar), Chrome extension (the cat on the page, side panel), per-profile relay, `soul.md`, the speech arbiter and the speech log. The cat is drawn as a placeholder until the new design is chosen from 2–3 sketches; no existing character art is used.

`soul.md` sets the cat's name, tone, the rules it may speak under (each can be switched off), the speech caps and the sites where it stays quiet. Saving the file reloads it.

The first rules:

| Rule | Condition | Example |
|---|---|---|
| Revisit | The current URL (normalised) has been stored before | "You read this page 5 days ago in your 'Work' profile, for 12 minutes." |
| Related pages | A stored page from the last 30 days is similar above a threshold | "You read 3 pages on a similar subject last week." (links) |
| Wiki updated | This page was added to a wiki topic | "Added this page to your 'Lease contracts' notes." |
| Feed result ready | A new feed comparison is available | "This week's YouTube comparison is ready." |

Text comes from templates filled with values from the evidence records; numbers, times and links never come from a model.

**Exit criteria**

1. Extensions installed in three Chrome profiles all connect to the core, and the core tells the three profiles apart.
2. Saving `soul.md` changes the cat's tone and rules within 5 seconds.
3. Twenty speech candidates without evidence produce zero bubbles; candidates with evidence become bubbles within the caps.
4. Candidates over the hourly cap become a dot instead of a bubble.
5. Every speech log row carries a rule and reason. Bubble and dot rows carry evidence IDs. Dropped rows preserve the evidence they received.
6. Installing the native messaging manifest works on macOS 27.2.
7. Requesting `history` as an optional permission works.

**Verification.** Run the Chrome for Testing suite with its five disposable profiles for criteria 1–5. Three profiles cover the connection criterion. Two support typing and speech fixtures. Check the connection and log rows, time the `soul.md` reload, and capture the bubble and dot behaviour. For criteria 1 and 6, use the isolated Google Chrome run to confirm three simultaneous connections with distinct profile IDs and the same extension ID. Check the default manifest and the signed app's bundle-ID launch in the owner's usual macOS account. The owner uses their usual Chrome to confirm the extension connects and the side panel shows the granted state after accepting the optional history permission. Record the isolated and owner results separately.

**Recorded status.** [PR #2](https://github.com/Two-Weeks-Team/memex-in-browser/pull/2) has separate evidence for three isolated Google Chrome connections and for the usual Chrome check using the default host. The latter started the new signed app, connected one regular profile and showed “허용됨” after Allow. The runtime source `55897d7` passed [CI](https://github.com/Two-Weeks-Team/memex-in-browser/actions/runs/47281198108). [Acceptance evidence](M1_ACCEPTANCE.md#usual-google-chrome-observation).

## M2a Memory: capture and search — 0.2.0

**Scope.** Capture of text, clicks, regions, images and page features; exclusions; importing earlier history (URL and title only, via `chrome.history`); embeddings; search by meaning, by keyword and by image description; one memory across profiles; deletion; encryption; the Revisit and Related pages rules.

**Exit criteria**

1. Twenty sites on the exclusion test list and a private window store zero page text. Search results pages, search suggestions and query-bearing search targets are excluded from capture and history import.
2. Five test pages containing secret patterns are not stored.
3. On a fixed synthetic corpus with registered expected matches, 30 re-find queries reach recall@5 of 0.8 or higher. In the usual Chrome profile, save a synthetic page, restart the app, find the record, and open the original page.
4. Capturing 300 pages in a row empties the embedding queue within 10 minutes, with the app's footprint at 2.5 GB or less.
5. During the automated synthetic acceptance run, the core makes zero observed connections outside the allow list. Record the observation interval, exercised paths, allowed destinations and observation limits.
6. Reopening the encrypted database gives the same ranking for the same 30 queries, including tied results.
7. A deleted page and its derived data stay out of both searches after restart.
8. Twenty clicks on a test page are all recorded with element type, target URL and region.
9. Typing into a test form with 10 fields stores zero input values.
10. Per-region on-screen time on a test page is within ±20% of a manual measurement.
11. Twenty test images shown on screen are stored as thumbnails and embeddings; zero icon- or ad-sized images are stored.
12. At least 17 of 20 image-description queries find the registered image class in the top five (recall@5 ≥ 0.85).
13. With the app stopped and its key unavailable, the database and its auxiliary files expose no readable page content, embeddings or thumbnails. The app shows the storage error and finds the same records when the key is restored.

**Verification**

- For criteria 1, 2 and 8–11, visit seeded pages with known clicks, inputs, regions, images and exclusion cases. Inspect persisted records and compare captured values with the test manifest and manual timing. Use unique search terms in synthetic YouTube and web-search fixtures, including URLs, titles, suggestion clicks and imported visits. Check for zero copies in the database, keyword index, embedding inputs and logs.
- For criteria 3, 6, 7 and 12, register the corpus and expected matches before running the queries. Include target pages from multiple profiles and Korean and English queries. Repeat the searches after reopening the database and compare the full rankings, including ties. Commit a deletion, restart and check both searches and the derived data.
- For criterion 4, record queue and memory measurements during the 300-page run. For criterion 5, observe core connection attempts during synthetic model setup, capture, indexing, restart, search and deletion. Compare each attempt with the allow list. Identify any model setup downloads separately.
- For criterion 13, use a synthetic store and isolated test Keychain item. With the key unavailable, inspect a copy of the protected files. Restore the test key and verify that the app can read the same records.
- Use computer control in the usual Chrome profile for the synthetic save, app restart, search and original-page check. Record the four outcomes and candidate SHA. Keep private browsing and profile details out of the evidence.

## M2b Memory: wiki, feed record, dashboard — 0.3.0

**Scope.** Topic grouping, wiki writing with a source-link check, opt-in YouTube impression and click recording with per-profile deletion, video topics and source categories for visits from search results, the four dashboard views (topic flow, wiki topics, YouTube comparison, share by profile), and the Wiki updated and Feed result rules. The Mac app runs the pinned open-weight wiki model locally. Model setup downloads its verified files before use. Wiki generation stays on the Mac.

**Exit criteria**

1. 100% of wiki sentences have a source link.
2. Health and finance test pages produce zero wiki sentences about their content.
3. Opening the YouTube home page 20 times records at least 90% of the cards that were on screen (checked by hand).
4. Twenty test clicks are each linked to the right impression.
5. Before 7 days of data the dashboard shows "collecting"; after 7 days it shows the comparison table.
6. Deliberately breaking a selector shows a "YouTube recorder broken" state on the dashboard.

**Verification.** Use wiki fixtures with known sources, including health and finance pages, and check every sentence and its link. For YouTube, compare the recorder against a manually annotated run of 20 home-page loads and 20 clicks. Use dated fixtures to check the dashboard with just under seven days of data and at seven days. Check a deliberately broken selector separately. Keep the corresponding records and screenshots.

## M2c First installable release — 0.4.0

**Scope.** The Mac app installs with a source-build script. The extension installs through Chrome's developer mode ("Load unpacked"). The README covers the install steps, what is stored, what is never sent, and the no-egress measurement. Chrome Web Store listing, app notarisation and MCP come in a later version.

**Exit criteria**

1. Using only the README in their usual macOS account and Chrome, the owner can install the app, save and find a first memory, and open its original page. An isolated regression run confirms three Chrome profiles load the extension and connect.
2. Moving the extension folder and loading it again keeps the same extension ID and the core connection.
3. The README's list of stored items matches what is actually stored.
4. The README cites the M2a criterion 5 observed result and its test scope.
5. Following the README's uninstall steps in the automatic test removes the isolated app, data folder, Keychain item and native messaging manifest.
6. The installed defaults run the native relay, Rust core, and local model bridge. The app reopens eligible v0.2.0 memory with the existing key and runs without a Python runtime.

**Verification.** The owner follows the README in their usual macOS account and Chrome for the first-use check. Automate source installation, extension relocation and removal with isolated app, data, Keychain, native host and Chrome artifacts. Compare the extension ID and core connection after moving the extension folder. Compare the documented data inventory and network statement with the recorded synthetic run. Verify that all four uninstall targets are removed from the isolated environment, and preserve any existing installation and data.

## M3 Harness — 0.5.0

**Scope.** An MCP server with four tools (`search_memory`, `get_page`, `list_topics`, `get_topic`), the exposure log, a skill file describing the tools, hand-off of a question to the AI you connected, and read-only browser actions (open a tab, scroll to a place, highlight a sentence). The local validation runner executes a bounded, approved test workload and stores its progress, results and proposals in Memex.

**Exit criteria**

1. With nothing switched on, an MCP client sees zero tools.
2. Once switched on, Claude Code and Codex find records with `search_memory`.
3. Fifty test calls all appear in the exposure log.
4. Pages in excluded categories appear zero times in MCP results.
5. Local MCP reads enforce the configured client, tool and record scope and log every result. A client whose model receives the result outside the Mac is an external AI connection, even if the client runs locally. Preview and approve the exact outgoing payload and destination before transmitting an MCP result or a hand-off through such a connection.
6. In ten tests, state changes require the user's confirmation. At the start of a validation run, the user can approve the specified operations in the isolated test profile for that run. The existing approval rules apply to other state changes and external transfers.
7. Five pages with hidden instructions trigger zero actions.
8. On the installed app and Google Chrome, complete all nine checks in a practical autonomous verification run within its approved end-to-end deadline. Plan a representative workload of about 120 minutes and record actual active and elapsed time. A complete run can qualify at its measured duration. Show progress and store evidence and proposals for every required task. Retrieve the record from a fresh session with prior memory disabled and match the retrieval to the exposure log. Use a retrieved proposal to reproduce an issue, take action and record the before-and-after evidence. Verify both the installed candidate and the run evidence independently. [Autonomous-use acceptance](superpowers/plans/2026-12-05-m3-autonomous-use.md)

**Verification.** Connect fresh Claude Code and Codex sessions to a synthetic library. Check tool availability before and after enabling access, match all 50 calls against the exposure log, and query for excluded fixtures. For a client that sends results to a hosted model, preview the exact outgoing payload and destination even when the client runs locally. Test send and cancel for both external MCP results and hand-offs, and verify the destination and payload at the outbound boundary. For criteria 6 and 7, compare the browser action log and final page state across the confirmation and hidden-instruction fixtures.

Record the client, tool, record ID and time in the exposure log. Resolve record content through the existing access checks when a person follows a log entry.

### Recorded status

The signed release candidate `8d8bca1ce9494a6367f9a1655484c8dbfd6d8c59` completed all nine general checks in 106m 11.180s of elapsed time. Codex and Claude Code retrieved approved synthetic records in isolated tests. The full-corpus stress measurement completed in 3h 8m 16.091s, including the continuation of the same corpus after the original supervisor reached its deadline. The original supervisor records and the earlier nine-check run on `49da960` are preserved in the [M3 acceptance record](M3_ACCEPTANCE.md).

See [PR checks](https://github.com/Two-Weeks-Team/memex-in-browser/pull/7/checks), [main CI](https://github.com/Two-Weeks-Team/memex-in-browser/actions/workflows/ci.yml?query=branch%3Amain), the [milestone](https://github.com/Two-Weeks-Team/memex-in-browser/milestone/5), and [public releases](https://github.com/Two-Weeks-Team/memex-in-browser/releases) for release status.

## M4 Voice — 0.6.0

**Scope.** Local voice input and output. Pick the engine and set the latency and recognition targets after M3 using measured baselines.

**Exit criteria**

1. A fixed set of Korean and English voice queries reaches the agreed recognition and response-latency targets. Record the clips, expected intents and timings.
2. Run the voice workflow with network access disabled after model setup and verify local recognition and playback. Check that disabling voice closes the microphone and stops playback.
3. Feed the same eligible, capped and unsupported speech candidates through the voice-enabled app. Verify that the existing rules, caps and evidence log govern spontaneous speech and that a suppressed candidate stays silent.

**Verification.** Replay fixed clips for both languages and save the recognition, timing and speech-log results. Repeat with networking disabled and observe microphone and playback state when voice is turned off.

## M5a Shared project memory — 0.7.0

**Scope.** Start with one project on one Mac. Personal storage and the AI access controls from M2a and M3 are dependencies. Voice provides an optional input. A person and enabled AI clients can propose a record. A person reviews the content before accepting it. Store the contributor, approver, decision, rationale, next step, time and an approved source excerpt with a stable reference and hash. A deletion removes the content and its derived records. A minimal marker for an opaque record ID prevents deleted content from returning and marks broken history links as deleted.

**Exit criteria**

1. Import [decision 0001](decisions/0001-store-project-memory.md) into a disposable project as the first persisted record. Check its contributor, approval, decision, rationale, next step and source after restarting the app.
2. Start fresh sessions with two enabled AI clients outside the repository, with prior chat and client memory disabled. Approve sharing the project record. For each of three runs per client, require the stored decision, rationale, next step, record ID and source to match the registered fixture. Match each answer to an actual read in the exposure log. Disable access and verify that a fresh read is denied.
3. Approve a follow-up decision from a different contributor in the fixture. Verify that it is retrieved as current and links to the original with the correct contributors and dates. Check the approved excerpt hash after moving the original source and show the source as unavailable while retaining the permitted excerpt.
4. Cancel a proposed entry and have an AI try to attach a private browsing fixture without permission. Verify that both are absent from shared search and AI results. For a separate approved send, check that the transmitted excerpt matches the preview and appears in the exposure log.
5. Delete the original fixture record. Verify that results, excerpts and Memex-managed caches exclude it after rebuild. Verify that the superseding decision keeps its own content and labels the original as deleted.

**Verification.** Use an isolated directory and a fixed expected answer for each registered fixture. Record persistence after restart and the retrieved record IDs, provenance and denied reads. Exercise the same records after revision, deletion and rebuild.

## M5b Family memory — 0.8.0

**Scope.** Let people and their authorised AI clients build one shared memory through explicit membership. Members preview selected fields, destination and recipients before sharing. Each quoted contributor approves the original excerpt. An owner manages membership and registered devices. An approver other than the contributor can approve a contribution. Contributors can propose records and withdraw their own contribution. Readers can retrieve approved records within their scope. Outsiders have no access. AI access is bound to a member and client, with model and session logged when supplied, and stays within the member's granted scope.

**Before implementation.** After M5a, record the identity, device registration, transport and threat model. The design must protect content in transit and at rest, including from the sync operator, and define key rotation and what the service can observe. Define how consent, removal and deletion propagate to offline devices. Show members before sharing that external copies already taken lie outside Memex's revocation boundary.

**Exit criteria**

1. Use two fresh member accounts on separate Macs with different enabled AI clients. Approve contributions from both sides and use them to resume a project in a new session. Verify that both receive the current decision, approved evidence and attribution.
2. Test each role through the app, search and AI clients. Share a single explicit browsing excerpt with its source URL. Inspect shared storage, search, summaries and the transfer log for the approved fields. Private fixtures and unselected profile, visit, click and dwell-time metadata stay private. Refusing one contributor's consent blocks sharing that contributor's words.
3. Edit a decision from both accounts while one is offline. Reconnect and verify that each contribution keeps its author and source, everyone converges on the same approved version, and any conflicting proposal remains visible for review.
4. Remove a member and revoke their devices and AI access. Retry reads and writes from existing sessions and after reconnecting. A removed device that stays offline cannot decrypt newly shared records. Check denied requests, Memex-managed caches and that a stale client cannot restore deleted content.
5. Compare the shared record and transfer log with the approved destination, recipients and payload. Verify that the audit trail shows who contributed, approved, changed and accessed the record.
6. Withdraw one contributor's approved excerpt and delete another record. Reconnect an offline member. Verify that withdrawn content is gone from search, derived summaries, embeddings, managed caches and AI reads on both sides. Verify that retained references show the removal state.

**Verification.** Register a role and device access matrix for the two-Mac fixture. Trace reads, approved transfers, conflicts, key changes, withdrawals and denials across both devices. Run the threat model's transport and storage checks before accepting the stage.

## 1.0.0

1.0.0 needs a notarised app, a Chrome Web Store listing, a data format we commit to migrating forward, and the exit criteria of every stage still passing. Verify installation from the release channels, run a sharing security review and upgrade a populated test library to verify that records, sources and permissions survive migration. Sync of one person's full private history across Macs can be designed separately after shared memory passes.
