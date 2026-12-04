#!/usr/bin/env python3
"""Probe real Pi RPC queue operations without starting a model or loading credentials."""
import argparse
import datetime
import json
import os
from pathlib import Path
import queue
import subprocess
import tempfile
import threading


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--node", required=True)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--temp-root", type=Path)
    args = parser.parse_args()
    subprocess.run(["systemd-detect-virt", "--vm", "--quiet"], check=True)
    records = []
    incoming = queue.Queue()
    with tempfile.TemporaryDirectory(dir=args.temp_root, prefix="queue-contract-") as directory:
        env = dict(os.environ, HOME=directory, PI_CODING_AGENT_DIR=str(Path(directory) / "agent"))
        process = subprocess.Popen([
            args.node, str(args.cli), "--mode", "rpc", "--offline", "--no-session",
            "--no-extensions", "--no-mcp", "--no-skills", "--no-context-files",
        ], cwd=directory, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True)

        def read():
            for line in process.stdout:
                try:
                    record = json.loads(line)
                except json.JSONDecodeError:
                    continue
                records.append(record)
                incoming.put(record)

        threading.Thread(target=read, daemon=True).start()
        serial = 0

        def call(kind, **fields):
            nonlocal serial
            serial += 1
            identifier = f"probe-{serial}"
            process.stdin.write(json.dumps({"id": identifier, "type": kind, **fields}) + "\n")
            process.stdin.flush()
            while True:
                record = incoming.get(timeout=30)
                if record.get("id") == identifier:
                    assert record.get("success"), record
                    return record.get("data", {})

        try:
            initial = call("get_state")
            assert not initial["isStreaming"], initial
            accepted = call("follow_up", message="Contract fixture — keep this queued.")
            idle = call("get_state")
            assert not idle["isStreaming"] and idle["pendingMessageCount"] == 1, idle
            call("abort")
            stopped = call("get_state")
            assert stopped["pendingMessageCount"] == 1, stopped
            cleared = call("clear_queue")
            assert cleared == {"steering": [], "followUp": ["Contract fixture — keep this queued."]}, cleared
            final = call("get_state")
            assert final["pendingMessageCount"] == 0 and not final["isStreaming"], final
            assert not any(record.get("type") == "agent_start" for record in records), records
            version = json.loads((args.cli.resolve().parents[2] / "package.json").read_text())["version"]
            report = {"date": datetime.datetime.now(datetime.timezone.utc).isoformat(),
                      "pi_version": version, "accepted": accepted, "idle_queue": idle["pendingMessageCount"],
                      "after_abort": stopped["pendingMessageCount"], "clear_response": cleared,
                      "final_queue": final["pendingMessageCount"], "model_runs": 0}
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n")
            print(json.dumps(report, ensure_ascii=False))
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


if __name__ == "__main__":
    main()
