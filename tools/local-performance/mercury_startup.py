"""Run the opt-in Mercury native gateway startup measurement."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import time

from artifacts import sha256
from host_startup import verified_owner_id
from process_counters import collect_process_counters


def run(test, env, directory):
    directory.mkdir()
    receipt = directory / "gateway.json"
    ack = directory / "counters-collected"
    env = {**env, "RELIQUARY_PERF_RECEIPT": str(receipt),
           "RELIQUARY_PERF_COUNTERS_ACK": str(ack)}
    with (directory / "test.log").open("xb") as output:
        with subprocess.Popen(
            [test, "mercury_startup_first_private_rel_response", "--ignored",
             "--nocapture", "--test-threads=1"],
            env=env, stdout=output, stderr=subprocess.STDOUT,
        ) as child:
            try:
                deadline = time.monotonic() + 300
                while child.poll() is None and time.monotonic() < deadline:
                    try:
                        observed = json.loads(receipt.read_bytes())
                    except (FileNotFoundError, json.JSONDecodeError, PermissionError):
                        time.sleep(0.015)
                        continue
                    if observed["phase"] == "first_response_observed":
                        break
                else:
                    raise RuntimeError(f"{directory.name}: startup milestone was not reached")
                counters = collect_process_counters(observed["process_id"])
                ack.touch(exist_ok=False)
                if child.wait(timeout=45):
                    raise RuntimeError(f"{directory.name}: startup test failed")
            except BaseException:
                if child.poll() is None:
                    child.kill()
                raise
    report = json.loads(receipt.read_bytes())
    if (report["phase"] != "complete" or report["mode"] != env["RELIQUARY_PERF_MODE"]
            or not report["source_and_staged_pair_unchanged"]):
        raise RuntimeError("Mercury evidence was not finalized")
    report["process"] = counters
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("test", "gateway", "probe", "rel", "phy", "rel-verify", "phy-verify",
                "embedding-profile", "output"):
        parser.add_argument(f"--{arg}", type=Path, required=True)
    parser.add_argument("--samples", type=int, choices=(1, 3, 5), default=3)
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    paths = {name: getattr(args, name).resolve(strict=True)
             for name in ("gateway", "probe", "test", "rel", "phy", "embedding_profile")}
    pins = {name: sha256(path) for name, path in paths.items()}
    profile = json.loads(paths["embedding_profile"].read_bytes())
    env = {name: value for name, value in os.environ.items()
           if not name.startswith("RELIQUARY_PERF_")}
    env.update({f"RELIQUARY_PERF_{name}": str(value) for name, value in {
        "REL": paths["rel"], "PHY": paths["phy"],
        "REL_OWNER_ID": verified_owner_id(args.rel_verify),
        "PHY_OWNER_ID": verified_owner_id(args.phy_verify),
        "GATEWAY_BINARY": paths["gateway"], "CORE_PROBE": paths["probe"],
        "QUERY": "Reliquary local performance witness",
        "EMBEDDING_MODEL": "local-performance-embedding",
        "EMBEDDING_PROFILE": paths["embedding_profile"],
        "EMBEDDING_DIMENSIONS": profile["dimensions"],
        "EMBEDDING_NORMALIZATION": profile["normalization"],
    }.items()})
    with (out / "samples.jsonl").open("x", encoding="utf-8") as records:
        for sample in range(1, args.samples + 1):
            for mode in ("empty_checkpoint", "verified_checkpoint_restart"):
                env["RELIQUARY_PERF_MODE"] = mode
                report = run(paths["test"], env, out / f"{sample}-{mode}")
                print(f"{sample} {mode}: {report['first_private_rel_rpc_ns'] / 1e6:.2f} ms",
                      flush=True)
                records.write(json.dumps(report) + "\n")
                records.flush()
    if any(sha256(path) != pins[name] for name, path in paths.items()):
        raise RuntimeError("a Mercury benchmark input changed")
    (out / "inputs.json").write_text(json.dumps(pins, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
