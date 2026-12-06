# M3 acceptance

## Release candidate

The signed Apple Silicon candidate was `8d8bca1ce9494a6367f9a1655484c8dbfd6d8c59`. Its representative run passed all nine checks in a dedicated Chrome Stable profile, with 6m 10.360s of active work and 6m 10.502s elapsed. The installed Chrome checks covered saving, reconnecting, retrieving and reopening a page. A separate focused check confirmed source-tab binding, cancellation, URL normalization and exclusion of all five hidden-instruction fixtures.

Both Codex and Claude Code used the signed app's isolated synthetic library. The Codex check withheld a cancelled result and delivered the exact approved response. Claude Code retrieved one approved synthetic record and was denied the same search after revocation. Temporary grants and client registrations were removed. The interruption check preserved the last committed journal event and displayed the interrupted state after restart. A separate stop check recorded that the isolated app and core had exited.

### General autonomous-use acceptance

Run `46b59e56` completed all nine checks with the same signed candidate in a separate isolated profile. Its approved plan fixed the workload at 185,000 documents, 6,000 chart images and 6,000 wiki fixtures. It saved the report and proposal after 106m 11.180s elapsed and recorded 106m 11.028s of active work. This completed run provides the general verification evidence for Roadmap criterion 8. The 120-minute figure guides workload planning. The preserved signed supervisor record has state `complete` and `acceptance_passed: false` under the supervisor's 120-minute active-work rule.

The signed app displayed the final nine-check report. All 26 events matched the original journal before and after app and core restart. A fresh local client retrieved the run and proposal. The six returned reads matched the exposure log, and revocation denied further reads. Replaying the proposal with the same synthetic fixture reproduced the denied read and then retrieved the record after an explicit grant.

### Full-corpus stress measurement

Supervised run `3a7e5072` saved its report after 2h 59m 55.047s, with eight checks passed and the corpus check incomplete at the configured deadline. A new process from the same signed core binary reopened the same encrypted corpus. The database snapshot at supervisor shutdown, about five seconds before 180 minutes, held all 190,000 indexed documents, 16,378 indexed images and 2,622 pending images with zero errors. The first status from the new process was about two seconds after 180 minutes and also showed 2,622 pending images and zero errors. The last successful status from the original core and the first successful status from the resumed core were 8.519s apart.

All 190,000 documents and 19,000 images finished indexing with zero pending records and zero embedding errors. Indexing finished 2h 59m 7.006s after the corpus check started, or 3h 7m 55.422s after the supervised plan started. After restarting the signed core on the same database, 120 of 120 keyword queries and 24 of 24 meaning queries retrieved the expected sources. The image query returned five valid chart sources. These retrieval checks finished 3h 8m 16.091s after the plan started. The completed measurement satisfies the approximately three-hour stress target. The original supervisor report retains its deadline outcome and eight passed checks.

### Recovery and fresh retrieval

The signed app showed the supervisor's deadline report and the stored proposal. All 31 stored events matched the original journal before and after restarting the app and core. A fresh local Qwen client recovered the same run and proposed action. Six returned reads matched the exposure log, and revocation denied later requests. The proposal replay used the same synthetic fixture with a deliberately revoked grant. A new client was first denied and could then retrieve the scoped record after an explicit grant.

## Historical candidate

The earlier local acceptance candidate was `49da9601ba9b1bbb3adceabfd03a06feb0ba0461`, version 0.5.0. A signed Apple Silicon app and Google Chrome Stable 158 used a dedicated profile, native messaging registration and data directory. Test inputs were synthetic. See the [acceptance plan](superpowers/plans/2026-12-05-m3-autonomous-use.md) and [release and first-use plan](superpowers/plans/2026-12-05-m3-release-and-first-use.md).

### Installed run

| Check | Observed result |
| --- | --- |
| Time and outcome | 9 of 9 required checks passed. The journal recorded 150m 33.386s of active work. The report and proposal were saved after 150m 33.517s of wall-clock time. |
| Chrome lifecycle | Saved an eligible page, restarted the app, found the record by keyword and meaning, and reopened its source. Open, scroll and highlight ran after confirmation. Ten cancellations and five hidden-instruction fixtures produced no browser action. |
| Scope and audit | All four MCP tools returned scoped results. Fifty successful results matched the log. The excluded fixture was absent. A fresh client saw zero tools and the read was rejected after revocation. An explicit grant restored the same scoped read. |
| Wiki sources | Screening excluded 3,000 of 3,000 protected fixtures and retained 2,971 of 3,000 ordinary fixtures. The long run checked source links and YouTube behavior in a separate Playwright Chromium profile. A follow-up on the same signed candidate and Chrome Stable profile verified two generated links to the expected source, opened that source, and excluded a protected fixture. |
| Large-corpus indexing | Indexed 190,000 documents and 19,000 chart thumbnails. After a core restart, 120 of 120 keyword queries and 24 of 24 meaning queries found the expected sources. The image query returned chart sources. The indexing and restart check accounted for about 94 percent of active time. Its fixtures used templated bilingual material. |
| Run control | The app showed start, progress and final states. Separate checks covered the app's stop button, deadline, interruption, cleanup and error reporting. |
| Durable retrieval | All 29 stored events matched the journal before and after app and core restart. A new client outside the checkout started with a check name and retrieved the same run. A fresh local model used the retrieved evidence and returned the stored recovery action in its own response. Six returned reads matched the exposure log. Revocation blocked both tools used by the fresh client. |

### External approval and recovery

- On the final signed core, a wrong destination or payload hash was rejected, cancellation withheld the response, approval returned the exact previewed response, and a confirmed question was delivered once. The installed Codex connection demonstrated cancellation, approval and revocation. Claude Code withheld a cancelled result and returned the approved synthetic result on the earlier candidate `ad2d35e`. Revocation on the final signed core was verified separately with scoped local clients. Direct Claude Code use on the final candidate was unrun because its temporary plugin needed a person to confirm activation. The temporary grants and registrations were removed.
- An earlier real run failed when the Rust test processes inherited model verification variables. The failure was retrieved from stored evidence and reproduced on its original candidate. Removing those variables for the test subprocesses changed the affected suite from two of six passing to six of six passing. A separate Chrome test race was fixed by waiting for the visible source notice before closing the source tab.
- The final proposal was followed in a short rerun of a deliberately revoked synthetic scope. The same fixture hash produced the same rejection and recovery after an explicit grant. A separate deliberately failing process on the final candidate produced a stored failure result and reproduction proposal.

### Review and limitations

Independent review reproduced the active-time calculation and found zero critical and zero important findings. Its minor findings included the templated corpus and proposal, the timing of the AI connection window, and the distinction between the Chrome Stable and Playwright Chromium checks.

Opening the AI connection window immediately after an app restart could show a read error before the core became ready. Persisted MCP retrieval remained available after the core started. Opening the window after confirming core readiness showed the audit and allowed revocation.

Local checks covered the Rust workspace, format and Clippy checks, a reproducible WASM build, Swift build and tests, Chrome extension tests, and 371 Python comparison tests with one optional test skipped. The GitHub exact-head and main CI results and regular-profile first use are separate release checkpoints. The earlier local acceptance applied to the implemented runtime, packaging and test trees.
