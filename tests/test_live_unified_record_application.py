"""Live unified reviewed-upstream -> typed adapter -> persistent business application.

Requires Docker, pinned reviewed archives, and a local Ollama model.
An independent Python oracle checks every intermediate input and final state.
"""
import json
import shutil
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path
from test_pinned_public_multifile import CACHE, run
from test_contract_driven_public import candidate
from test_contract_driven_multicapability_public import snapshot


def main():
    binary = Path(sys.argv[1]).resolve(strict=True)
    model = sys.argv[2]
    with tempfile.TemporaryDirectory(prefix="composer-record-app-") as tmp:
        root = Path(tmp)
        target = root / "target"
        (target / "src").mkdir(parents=True)
        (target / "tests").mkdir()
        (target / "Cargo.toml").write_text(
            '[package]\nname="native_archive"\nversion="0.1.0"\nedition="2024"\n', encoding="utf-8")
        (target / "src/lib.rs").write_text("// Reviewed integration target.\n", encoding="utf-8")
        (target / "tests/title.rs").write_text(
            'use native_archive::title_similarity;\n#[test] fn oracle(){assert_eq!(title_similarity("abc","abc"),1.0);assert_eq!(title_similarity("abc","xyz"),0.0);assert!((title_similarity("MARTHA","MARHTA")-17.0/18.0).abs()<1e-12);}\n', encoding="utf-8")
        (target / "tests/checksum.rs").write_text(
            'use native_archive::document_checksum;\n#[test] fn oracle(){assert_eq!(document_checksum(b""),1);assert_eq!(document_checksum(b"123456789"),0x091e01de);}\n', encoding="utf-8")
        inventory = {"schema_version": 2, "archive_sha256": {
            "strsim@0.11.1": "7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f",
            "adler2@2.0.1": "320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa"},
            "approved_sources": [candidate("strsim", "0.11.1", s, "https://github.com/rapidfuzz/strsim-rs",
                "76c5a900e6e12cfc605eee5ab6e36300384c8682") for s in
                ("jaro", "jaro_winkler", "sorensen_dice", "normalized_levenshtein")] +
                [candidate("adler2", "2.0.1", "adler32_slice", "https://github.com/oyvindln/adler2",
                "89a031a0f42eeff31c70dc598b398cbf31f1680f")]}
        inv = root / "inventory.json"
        inv.write_text(json.dumps(inventory), encoding="utf-8")
        examples = [("abc", "abc", "annual report", 1000), ("MARTHA", "MARHTA", "123456789", 944),
                    ("abc", "xyz", "other", 0)]
        records = [{"similarity_milli": d, "fingerprint": zlib.adler32(c.encode())}
                   for _, _, c, d in examples]
        upstream = {"id": "integrity-library", "description": "Compute document similarity and checksum in Rust",
            "build": {"kind": "reviewed_upstream", "construction": {
                "requirement": "Build a stateless Rust document integrity library. Expose title_similarity, comparing two read-only UTF-8 titles with standard Jaro similarity without a Winkler prefix bonus as a double-precision floating-point score. Expose document_checksum, calculating the Adler-32 checksum of a read-only byte slice and returning a 32-bit unsigned integer.",
                "contracts": {"title_similarity": "tests/title.rs", "document_checksum": "tests/checksum.rs"},
                "target": str(target), "inventory": str(inv), "registry_cache": str(CACHE),
                "license_reviewed": True, "package": "native_archive",
                "outputs": {"title_similarity": {"field": "similarity_milli", "scale": 1000},
                            "document_checksum": {"field": "fingerprint"}},
                "rust_image": run("docker", "image", "inspect", "rust:1.99-slim", "--format", "{{.Id}}").stdout.strip()}},
            "acceptance": {"records": [{"title_similarity": [a, b], "document_checksum": [c]}
                                      for a, b, c, _ in examples], "expected_records": records}}

        def oracle(rows):
            checksum_total = score_total = 0
            cases = []
            for checksum, score in rows:
                checksum_total += checksum
                score_total += score
                cases.append({"path": "/api/record_document", "status": 200,
                    "request": {"checksum": checksum, "score_milli": score},
                    "response": {"checksum_total": checksum_total, "score_total": score_total, "result": checksum_total}})
            return {"cases": cases, "restart_cases": [{"path": "/api/read_score", "status": 200,
                "request": {}, "response": {"checksum_total": checksum_total, "score_total": score_total,
                                            "result": score_total}}],
                "expected_state": {"checksum_total": checksum_total, "score_total": score_total}}

        scalar = {"id": "audit-service", "description": "Persist document checksum and similarity totals",
            "build": {"kind": "scalar", "initial": {"checksum_total": 0, "score_total": 0},
                "requirement": "Build a persistent audit service. Operation record_document accepts integer checksum and integer score_milli, increases checksum_total by checksum and score_total by score_milli, and returns the new checksum_total. Operation read_score accepts no arguments, changes no state and returns score_total."},
            "acceptance": oracle([(9, 2), (5, 8)])}
        dest = root / "published"
        request = root / "request.json"
        config = {"requirement": "Build a document audit application with exactly two subsystems: a Rust document integrity library computing checksums and title similarity, and a persistent audit service that depends on the integrity library and records each result using record_document.",
            "catalog": [scalar, upstream], "record_pipeline": oracle([(r["fingerprint"], r["similarity_milli"]) for r in records]),
            "destination": str(dest)}
        before = snapshot(target)
        request.write_text(json.dumps(config), encoding="utf-8")
        exe = root / binary.name
        shutil.copy2(binary, exe)
        proc = subprocess.run([str(exe), model, str(request)], capture_output=True,
                              text=True, encoding="utf-8", errors="replace", timeout=900)
        assert snapshot(target) == before
        if proc.returncode:
            assert not dest.exists(), "failed transaction published"
            raise RuntimeError(proc.stderr[-5000:])
        evidence = json.loads(proc.stdout)
        flow = evidence["runtime"]["record_pipeline"]
        assert flow["independent_record_flow_verified"] is True
        assert flow["records"] == 3 and flow["runtime"]["http_cases"] == 4
        assert flow["runtime"]["database_verified"] and flow["runtime"]["restart_verified"]
        assert evidence["whole_architecture_verified"] is False
        assert dest.joinpath("record-pipeline.json").is_file()
        print(json.dumps({"record_pipeline_verified": True, "records": 3,
                          "http_cases": 4, "published": True}), flush=True)


if __name__ == "__main__":
    main()
