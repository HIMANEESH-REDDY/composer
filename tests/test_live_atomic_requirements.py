"""Live advisory decomposition pilot. Expected anchors never enter model prompts."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time

CASES = [
    {
        "id": "ceramic-workshop",
        "source": "Potters register clay batches and schedule kiln firings. The firing scheduler depends on the batch registry. Keep firing logs for 90 days. Never publish customer addresses. SMS alerts are optional.",
        "expected": [
            ("functional", "register clay batches"),
            ("functional", "schedule kiln firings"),
            ("dependency", "depends on the batch registry"),
            ("constraint", "90 days"),
            ("exclusion", "Never publish customer addresses"),
            ("optional", "SMS alerts are optional"),
        ],
    },
    {
        "id": "seed-library",
        "source": "Members search seed varieties and reserve packets. Staff approve reservations and record returns. Retain records for 12 months. Do not collect payment details. An email reminder is optional.",
        "expected": [
            ("functional", "search seed varieties"),
            ("functional", "reserve packets"),
            ("functional", "approve reservations"),
            ("functional", "record returns"),
            ("constraint", "12 months"),
            ("exclusion", "Do not collect payment details"),
            ("optional", "An email reminder is optional"),
        ],
    },
    {
        "id": "acoustic-survey",
        "source": "Researchers import recordings and annotate intervals. The annotation exporter depends on the recording index. Export files must be smaller than 20 MB. Never transmit raw recordings. A map preview is optional.",
        "expected": [
            ("functional", "import recordings"),
            ("functional", "annotate intervals"),
            ("dependency", "depends on the recording index"),
            ("constraint", "20 MB"),
            ("exclusion", "Never transmit raw recordings"),
            ("optional", "A map preview is optional"),
        ],
    },
]

def run_case(binary, model, case, root, extra_args=()):
    source = case["source"]
    raw = source.encode("utf-8")
    path = root / (case["id"] + ".txt")
    path.write_bytes(raw)
    start = time.monotonic()
    result = {"id": case["id"], "expected": case["expected"], "source": source}
    try:
        p = subprocess.run([str(binary), model, str(path), *extra_args], capture_output=True,
                           encoding="utf-8", timeout=285)
        result["exit_code"] = p.returncode
        if p.returncode:
            result["error"] = p.stderr.strip()[:2000]
            result["passed"] = False
            return result
        draft = json.loads(p.stdout)
        result["draft"] = draft
        atoms = draft["atoms"]
        cursor = 0
        for a in atoms:
            left, right = a["start_byte"], a["end_byte"]
            assert cursor <= left < right <= len(raw)
            assert not raw[cursor:left].decode("utf-8").strip()
            assert raw[left:right].decode("utf-8") == a["text"]
            cursor = right
        assert not raw[cursor:].decode("utf-8").strip()
        assert draft["source"] == source
        assert draft["source_sha256"] == hashlib.sha256(raw).hexdigest()
        assert draft["execution_authorized"] is False
        assert draft["independently_verified"] is False
        result["source_integrity"] = True
        matched = []
        for kind, anchor in case["expected"]:
            indices = [i for i,a in enumerate(atoms) if anchor in a["text"] and a["kind"] == kind]
            matched.append({"kind": kind, "anchor": anchor, "indices": indices})
        counts = [m["indices"][0] for m in matched if len(m["indices"]) == 1]
        result["matched"] = matched
        result["distinct_correct_atoms"] = len(set(counts))
        result["passed"] = (len(counts) == len(matched) == len(set(counts)) == len(atoms))
    except (OSError, ValueError, KeyError, AssertionError, subprocess.TimeoutExpired) as exc:
        result["error"] = str(exc)[:2000]
        result["passed"] = False
    finally:
        result["elapsed_seconds"] = round(time.monotonic() - start, 3)
    return result

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("model")
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.report.exists():
        raise SystemExit("refusing to overwrite existing report")
    observations = []
    with tempfile.TemporaryDirectory(prefix="composer-atomic-pilot-") as tmp:
        for case in CASES:
            observation = run_case(binary, args.model, case, Path(tmp))
            observations.append(observation)
            print(json.dumps({"id": observation["id"], "passed": observation["passed"],
                              "elapsed_seconds": observation["elapsed_seconds"],
                              "distinct_correct_atoms": observation.get("distinct_correct_atoms"),
                              "error": observation.get("error")}), flush=True)
    report = {"scope": "live advisory decomposition pilot, not application acceptance",
              "model": args.model, "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
              "passed": sum(x["passed"] for x in observations), "total": len(observations),
              "observations": observations}
    args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"passed": report["passed"], "total": report["total"]}), flush=True)
    return int(report["passed"] != report["total"])

if __name__ == "__main__":
    raise SystemExit(main())
