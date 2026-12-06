"""A new local MCP client and a new Qwen inference context, with no prior turns."""

import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile


def request(core, method, params):
    metadata = {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "fresh-local-memex-verification", "version": "1"},
    }
    with tempfile.TemporaryDirectory(prefix="memex-fresh-client-") as workspace:
        document = {"jsonrpc": "2.0", "id": 1, "method": method, "params": {"_meta": metadata, **params}}
        response = subprocess.run([core, "mcp"], input=json.dumps(document) + "\n",
                                  cwd=workspace, text=True, capture_output=True, timeout=55, check=True)
    return json.loads(response.stdout)["result"]


def retrieve(core, tool, arguments):
    result = request(core, "tools/call", {"name": tool, "arguments": arguments})
    if result["isError"]:
        raise PermissionError("The fresh client could not read the approved scope.")
    return json.loads(result["content"][0]["text"])


def propose(app, evidence):
    payload = json.dumps({"task": "follow_up", "prompt": json.dumps(evidence, ensure_ascii=False)}).encode()
    env = {**os.environ}
    env.pop("MIB_MCP_TOKEN", None)
    with tempfile.TemporaryDirectory(prefix="memex-fresh-model-") as workspace:
        run = subprocess.run([app / "Contents/MacOS/mib-model", os.environ["MIB_WIKI_MODEL_PATH"], "wiki"],
                             input=struct.pack("<I", len(payload)) + payload, capture_output=True,
                             cwd=workspace, env=env, timeout=100, check=True)
    size = struct.unpack("<I", run.stdout[:4])[0]
    reply = json.loads(run.stdout[4:4 + size])["generated"].strip()
    if reply.startswith("```"):
        reply = reply.split("\n", 1)[1].rsplit("```", 1)[0].strip()
    proposed = json.loads(reply)
    assert proposed["run_id"] == evidence["run_id"]
    assert proposed["check"] == evidence["check"]
    assert isinstance(proposed["next_action"], str) and proposed["next_action"].strip()
    return proposed


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: m3_fresh_client.py APP 'TEST NAME OR SYMPTOM'")
    app = Path(sys.argv[1]).resolve()
    core = app / "Contents/MacOS/mib-core"
    results = retrieve(core, "search_memory", {"query": sys.argv[2]})["records"]
    runs = [record["record_id"] for record in results if record["record_id"].startswith("run:")]
    assert len(runs) == 1, "Grant one matching validation run for this verification."
    run = retrieve(core, "get_page", {"record_id": runs[0]})["record"]
    finish = next(item for item in reversed(run["events"]) if item["kind"] == "finished")
    source = next(item for item in run["events"]
                  if item["kind"] == "step_finished" and item["check"] == finish["proposal"]["check"])
    evidence = {
        "run_id": run["run_id"], "candidate": run["candidate"], "check": source["check"],
        "observed": source["observed"], "source": source["evidence"],
        "stored_proposal": finish["proposal"]["action"],
    }
    proposal = propose(app, evidence)
    print(json.dumps({"evidence": evidence, "proposal": proposal}, ensure_ascii=False))


if __name__ == "__main__":
    main()
