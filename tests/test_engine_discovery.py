"""Live metadata-only discovery. No package names or upstream API mappings supplied."""
import json
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.request

MODEL = "qwen2.5:3b-instruct"
DIGEST = "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b"
REQUIREMENT = (
    "Build a title matching utility with two reusable Rust functions. "
    "Expose jaro_similarity taking two borrowed UTF-8 strings and returning f64 Jaro similarity. "
    "Expose edit_distance taking two borrowed UTF-8 strings and returning usize Levenshtein edit distance."
)

def main():
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open("http://127.0.0.1:11434/api/tags", timeout=10) as response:
        tags = json.load(response)["models"]
    assert any(m["name"] == MODEL and m["digest"] == DIGEST for m in tags), "model pin mismatch"
    with tempfile.TemporaryDirectory(prefix="composer-upstream-discovery-") as tmp:
        req = Path(tmp) / "requirement.txt"
        req.write_text(REQUIREMENT, encoding="utf-8")
        registry = Path.home() / ".cargo" / "registry"
        registry.mkdir(parents=True, exist_ok=True)
        result = subprocess.run(
            ["composer-discover-requirements", MODEL, str(req), str(registry), "KUNDURUHIMANEESHREDDY"],
            capture_output=True, text=True, timeout=1200)
        if result.returncode:
            print(result.stdout[-18000:], flush=True)
            raise RuntimeError(result.stderr[-2000:])
        report = json.loads(result.stdout)
        assert report["discovery_complete"] is True
        assert report["review_required"] is True and report["execution_authorized"] is False
        assert report["independently_verified"] is False
        signatures = {c["interface"]["name"]:c["signature"] for c in report["components"]}
        assert signatures == {"jaro_similarity":"jaro_similarity(&str,&str)->f64",
                              "edit_distance":"edit_distance(&str,&str)->usize"}, signatures
        for component in report["components"]:
            assert component["candidate_count"] >= 1 and component["execution_authorized"] is False
            assert component["review_required"] is True
            attempts = component["discovery_attempts"]
            assert 1 <= len(attempts) <= 4
            assert attempts[-1]["inspected_packages"] >= 1
            for candidate in attempts[-1]["candidates"]:
                assert re.fullmatch(r"[0-9a-f]{40}", candidate["upstream_commit"])
                assert candidate["upstream_repository"].startswith("https://github.com/")
                assert "kunduruhimaneeshreddy/" not in candidate["upstream_repository"].lower()
                assert candidate["package"] and candidate["public_symbol"] and candidate["version_requirement"]
            print(json.dumps(component), flush=True)
        print("DISCOVERY_REPORT "+json.dumps(report), flush=True)
        print("PASS live real-model requirements-driven discovery for both interfaces")
        print("NOT verified: candidate semantics, source/license review, integration, execution or deployment")

if __name__ == "__main__":
    main()
