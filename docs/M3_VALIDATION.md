# M3 local validation and retrieval

The 0.5.0 candidate includes a local MCP server, a browser evidence workflow, and a validation runner. Build the checked-out candidate with `scripts/install.sh`. The source checkout and the installed app must have the same Git commit.

## AI connections

Open **AI 연결** from the Memex menu. Choose the client, where its model runs, the tools it needs, and the records it can read. Configure the client to start `Contents/MacOS/mib-core mcp` from the installed app. Pass `MIB_MCP_TOKEN` from the new grant and `MIB_HOME` if the installed app uses a custom data folder. The server uses standard input and output and connects to the existing app over a local Unix socket. [MCP transports](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)

Clients that run inference outside the Mac require approval for each result. Select **전송 내용 확인** in **AI 연결** to review that request’s exact payload and destination before approving it. The same window shows the exposure log, offers access revocation and queues a confirmed question for a chosen client's MCP prompt list. [Memex memory skill](../skills/memex-memory/SKILL.md)

## Run a validation plan

Prepare a separate QA directory, such as a new private directory in `/private/tmp`. Create a `.memex-validation` file at its root. Keep the candidate app, data and Chrome profile in that directory. Configure `MIB_APP_PATH`, `MIB_HOME` and `MIB_NATIVE_HOST_DIR` before installation. Set the host directory to `NativeMessagingHosts` inside the QA Chrome profile. Close the QA profile before the runner launches it. Each QA root can run one validation at a time. Its native messaging host starts the test app in the background. Launch the candidate app explicitly when you need to inspect its menu or windows.

For manual QA, load the generated `extension` directory in that Chrome profile through Developer mode and **Load unpacked**. The browser lifecycle check loads the extension into its own Chrome Stable QA process on each launch.

In **브라우저 동작**, enter the source URL and, for scroll or highlight, an exact quote. Review the action, source and quote before approving. For scroll or highlight, leave that source open in the current tab.

The JSON plan records the objective, exact commit and version, absolute workspace and installed paths, the tools and the time limit. The Python path selects a QA environment that has Playwright and the project's existing test dependencies. Rust and Swift run the product and its validation supervisor.

```json
{
  "objective": "Verify the installed Chrome capture and restart path",
  "candidate": "the 40-character SHA of the clean source checkout",
  "version": "0.5.0",
  "mode": "regression",
  "limit_seconds": 180,
  "checks": ["browser_lifecycle", "installed_boundary"],
  "workspace": "/private/tmp/memex-qa/source",
  "bundle": "/private/tmp/memex-qa/app/Memex in Browser.app",
  "chrome_profile": "/private/tmp/memex-qa/chrome",
  "cargo": "/absolute/path/to/cargo",
  "node": "/absolute/path/to/node",
  "python": "/absolute/path/to/qa/bin/python"
}
```

```sh
"$MIB_APP_PATH/Contents/MacOS/mib-core" validation preview plan.json
"$MIB_APP_PATH/Contents/MacOS/mib-core" validation run plan.json --approve EXACT_SHA256_FROM_PREVIEW
```

Open **검증 실행** from the candidate app menu to see the current step, elapsed time, result and evidence. Use **실행 중지** to stop the running check and its process group. The CLI alternative is `validation stop RUN_ID`. The journal and evidence stay under `$MIB_HOME/validation/RUN_ID`. Memex replays journal entries through the last committed position and reports a run as interrupted if its supervisor exits before saving a terminal result. A forced `SIGKILL` can leave the running check alive after the run is marked interrupted.

An acceptance plan includes all nine named checks. Measure representative work and plan for about 120 minutes. Save the report and proposal within the approved supervisor limit of at most 180 minutes and record both elapsed time and the union of active intervals. The signed v0.5.0 supervisor computes `acceptance_passed` using its 120-minute active-work rule. Release verification uses the completed checks and recovery evidence at the measured duration, while preserving the original supervisor result. The approximately three-hour corpus stress measurement records any work that continues after its supervisor deadline separately. [Acceptance plan](superpowers/plans/2026-12-05-m3-autonomous-use.md)
