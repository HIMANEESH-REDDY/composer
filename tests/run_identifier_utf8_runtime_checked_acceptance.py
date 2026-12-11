"""Versioned offline identifier/UTF-8 acceptance; original trial bindings remain unchanged."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import urllib.request

from run_cross_registry_remaining import (
    cache_digest, read_owner_authorization, retain_verified_bundle, split_stage_timing,
)
from run_retained_publication_audit import audit, canonical, load, regular, require, sha
from test_live_discovered_dependency_graph import case, field, slot

ROOT = Path(__file__).resolve().parent.parent
EVIDENCE = "docs/validation/identifier-utf8-dependency-and-fixture-preflight-20261209.json"
NAME = "identifier-utf8"
MODEL = "qwen2.5:3b-instruct"
MODEL_DIGEST = "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b"
BOUND = (
    "tests/run_identifier_utf8_runtime_checked_acceptance.py", "tests/run_identifier_utf8_offline_acceptance.py",
    "tests/run_identifier_utf8_acceptance.py",
    "tests/run_cross_registry_remaining.py",
    "tests/run_retained_publication_audit.py",
    "tests/test_live_discovered_dependency_graph.py", EVIDENCE,
)


def fixture_request(evidence):
    f = evidence["fixture"]["case"]
    name, lang, d1, d2, fi, fo, si, so, samples = f
    edges = {NAME: evidence["fixture"]["component_edges"]}
    require(name == NAME and lang == "Python" and len(samples) == 5, "fixture mismatch")
    require(len(edges[NAME]) == 2, "component edge inventory mismatch")
    slots = [
        dict(slot(d, [field(*inp, d)], [field(*out, "Result of: " + d)],
                  [case({inp[0]: row[a]}, {out[0]: row[b]}) for row in samples[:3]]),
             required_language=language)
        for d, inp, out, a, b, language in (
            (d1, fi, fo, 0, 1, "Python"), (d2, si, so, 1, 2, "JavaScript"))
    ]
    for s, extra in zip(slots, edges[NAME], strict=True):
        s["contract_cases"].extend(extra)
    require([len(s["contract_cases"]) for s in slots] == [3, 7], "contract inventory mismatch")
    require(all(len(y.encode("utf-8")) == z for _, y, z in samples), "graph oracle mismatch")
    require(all(len(c["input"][si[0]].encode("utf-8")) == c["expected_output"][so[0]]
                for c in slots[1]["contract_cases"]), "byte oracle mismatch")
    req = {"requirement": f"Build a Python producer and a JavaScript consumer. Producer: {d1}. Consumer: {d2}. The consumer uses the producer's result as input.",
           "slots": slots, "graph_cases": [case({"0": {fi[0]: x}}, {"0": {fo[0]: y}, "1": {so[0]: z}}) for x,y,z in samples],
           "allow_single_runtime": False, "excluded_owners": ["KUNDURUHIMANEESHREDDY"]}
    return f, edges, req


def identity(row):
    return row["repository"].lower(), row["commit"], row["entrypoint"]


MAX_BUNDLE_BYTES = 64 * 1024 * 1024


def bundle_bytes(row):
    path = Path(row["path"])
    require(path.is_absolute() and path.is_file() and not path.is_symlink(),
            "regular absolute reviewed bundle required")
    with path.open("rb") as file:
        data = file.read(MAX_BUNDLE_BYTES + 1)
    require(0 < len(data) <= MAX_BUNDLE_BYTES and
            data.startswith((b"# v2 git bundle\n", b"# v3 git bundle\n")),
            "invalid or oversized reviewed bundle")
    require(sha(data) == row["sha256"], "reviewed bundle digest mismatch")
    return data


def reviewed_bundles(review, sources):
    rows = review["reviewed_bundles"]
    require(isinstance(rows, list) and len(rows) == len(sources),
            "exact offline bundle inventory required")
    expected = {identity(s): s["tree"] for s in sources}
    actual = {}
    for row in rows:
        require(set(row) == {"repository", "commit", "entrypoint", "tree", "sha256", "path"},
                "reviewed bundle fields mismatch")
        key = identity(row)
        require(key in expected and key not in actual and row["tree"] == expected[key],
                "reviewed bundle source or tree mismatch")
        bundle_bytes(row)
        actual[key] = {k: row[k] for k in ("repository", "commit", "entrypoint", "tree", "sha256")}
    return [actual[identity(s)] for s in sources]


def preflight(exe, reviews, evidence):
    require(set(reviews) == {NAME}, "exactly one case required")
    review = reviews[NAME]
    require(set(review) == {"python_image_id", "node_image_id", "approved_sources",
                            "manifest_provisioning", "reviewed_bundles"}, "review fields mismatch")
    sources = evidence["candidates"]
    expected = [identity(s) for s in sources]
    approvals = review["approved_sources"]
    require(len(approvals) == 2 and {identity(s) for s in approvals} == set(expected)
            and all(set(s) == {"repository","commit","entrypoint","license_reviewed"}
                    and s["license_reviewed"] is True for s in approvals), "exact source review mismatch")
    require([review["python_image_id"], review["node_image_id"]] ==
            [s["runtime_image_id"] for s in sources], "runtime image mismatch")
    caches = review["manifest_provisioning"]
    require(set(caches) == {"python_cache", "npm_cache"}, "cache inventory mismatch")
    digests = {k: cache_digest(v) for k,v in caches.items()}
    require(list(digests.values()) == [sources[0]["empty_cache_sha256"]]*2, "nonempty or changed cache")
    bundles = reviewed_bundles(review, sources)
    f, edges, req = fixture_request(evidence)
    regular(exe.resolve().parent,exe.name)
    require(exe.is_file() and not exe.is_symlink(), "regular executable required")
    packet = {"case":NAME, "executor_sha256":sha(exe.read_bytes()),
              "bound_files":{p:sha(regular(ROOT,p).read_bytes()) for p in BOUND},
              "fixture_sha256":sha(canonical(f).encode()),
              "component_contract_sha256":sha(canonical([s["contract_cases"] for s in req["slots"]]).encode()),
              "cache_sha256":digests, "sources":expected,
              "runtime_images":[s["runtime_image_id"] for s in sources],
              "model":MODEL,"model_digest":MODEL_DIGEST,
              "reviewed_bundles":bundles}
    return packet, f, edges, req


def verify_provisioning(model, evidence):
    discovery = model["upstream_discovery"]
    sources = evidence["candidates"]
    require(discovery["manual_component_catalog_supplied"] is False, "manual catalog")
    require([identity(s) for s in discovery["selected"]] == [identity(s) for s in sources],
            "selected source mismatch")
    proofs = discovery["manifest_provisioning"]
    require(len(proofs)==2, "provisioning inventory mismatch")
    for proof, source, eco, manifest in zip(proofs, sources, ("python","npm"), ("pyproject.toml","package.json"), strict=True):
        require(proof["ecosystem"]==eco and proof["manifest"]["path"]==manifest
                and proof["manifest"]["sha256"]==source["files_sha256"][manifest]
                and proof["manifest_requirements"]=={}
                and proof["no_runtime_dependencies_declared"] is True
                and proof["dependency_requirements_inferred_from_static_manifest"] is True
                and proof["installation_exit_code"]==0
                and proof["runtime_image_id"]==source["runtime_image_id"], "empty runtime closure mismatch")


def verify_capsule_sources(publication, evidence):
    base=regular(publication,"application/.composer/polyglot/components",True)
    for i,source in enumerate(evidence["candidates"]):
        capsule=regular(base,f"discovered-process-{i}/capsule",True)
        manifest=load(capsule,"manifest.json")
        known=source["files_sha256"]
        observed=set()
        for row in manifest["files"]:
            rel=row["source_path"].replace(chr(92),"/")
            generated=("composer_library_process.py" if i==0 else "composer_library_process.cjs")
            if rel==generated and row["capsule_path"].replace(chr(92),"/")=="source/"+generated:
                continue
            require(rel in known and row["sha256"]==known[rel],"unreviewed capsule source bytes")
            observed.add(rel)
        require(source["entrypoint"] in observed,"reviewed callable file absent")


def verify_model():
    with urllib.request.urlopen("http://127.0.0.1:11434/api/tags",timeout=5) as response:
        tags=json.load(response)["models"]
    require(any(t["name"]==MODEL and t["digest"].removeprefix("sha256:")==MODEL_DIGEST
                for t in tags),"local model identity mismatch")


def verify_runtime(images):
    """Fail closed before consuming approval; no pulls or upstream execution."""
    def checked(args):
        try:
            result = subprocess.run(["docker", *args], capture_output=True,
                                    text=True, encoding="utf-8", errors="replace", timeout=20)
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise ValueError("Docker runtime preflight unavailable: " + type(exc).__name__) from exc
        require(result.returncode == 0, "Docker runtime preflight failed: " + args[0])
        return result.stdout.strip()
    require(checked(["info", "--format", "{{.OSType}}"]) == "linux",
            "Docker Linux engine required")
    for image in images:
        require(checked(["image", "inspect", "--format", "{{.Id}} {{.Os}}", image])
                == image + " linux", "Pinned Linux image mismatch")
    require(checked(["info", "--format", "{{.OSType}}"]) == "linux",
            "Docker Linux engine disappeared during preflight")


def runtime_failure_evidence(images, stderr):
    """Classify infrastructure loss without retrying or changing approval scope."""
    text = stderr.lower()
    signals = ("failed to connect to the docker api", "cannot connect to the docker daemon",
               "docker daemon is not running", "dockerdesktoplinuxengine")
    observed = any(signal in text for signal in signals)
    try:
        verify_runtime(images)
        available = True
        diagnostic = None
    except (ValueError, OSError) as exc:
        available = False
        diagnostic = str(exc)[:512]
    return {"classification": "runtime_unavailable" if observed or not available
            else "constructor_failure_unclassified",
            "daemon_loss_reported": observed, "runtime_available_after_failure": available,
            "post_failure_diagnostic": diagnostic, "automatic_retry": False}


def main(argv=None):
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("exe","reviews","output"):
        p.add_argument("--"+name, required=True, type=Path)
    p.add_argument("--owner-authorization",type=Path)
    p.add_argument("--check-only",action="store_true")
    a=p.parse_args(argv)
    try:
        require(not a.output.exists(), "fresh output required")
        evidence=load(ROOT,EVIDENCE)
        review_bytes=a.reviews.read_bytes()
        reviews=json.loads(review_bytes)
        packet,f,edges,req=preflight(a.exe,reviews,evidence)
        packet["reviews_sha256"]=sha(review_bytes)
        packet["output"]=str(a.output.resolve())
        packet["requested_construction_attempts"]=1
        packet_hash=sha(canonical(packet).encode())
        if a.check_only:
            verify_runtime(packet["runtime_images"])
            print(json.dumps({"packet":packet,"packet_sha256":packet_hash,"execution_authorized":False},indent=2))
            return 0
        require(a.owner_authorization is not None, "explicit owner authorization required")
        auth,auth_hash=read_owner_authorization(a.owner_authorization,review_bytes)
        require(packet_hash in auth["evidence"] and auth["cache_sha256"]=={NAME:packet["cache_sha256"]},
                "exact packet and cache authorization required")
        review=reviews[NAME]
        verify_model()
        verify_runtime(packet["runtime_images"])
        marker=a.owner_authorization.with_name(a.owner_authorization.name+".consumed")
        with marker.open("x",encoding="ascii") as file:
            file.write(auth_hash+"\n"+packet_hash+"\n")
        a.output.mkdir(exist_ok=False)
        report={"status":"failed","packet_sha256":packet_hash,"owner_authorization_sha256":auth_hash,
                "authorization_scope":"owner-authorized-development","independent_release_certified":False,
                "fixture_sha256":packet["fixture_sha256"],"component_contract_sha256":packet["component_contract_sha256"],
                "reviewed_bundles":packet["reviewed_bundles"]}
        try:
            with tempfile.TemporaryDirectory(prefix="id-",dir=a.output.resolve()) as tmp:
                stage=Path(tmp); target=stage/"target"; target.mkdir()
                output=stage/"publication"
                (target/"README.md").write_text(req["requirement"],encoding="utf-8")
                frozen={}
                for k,v in review["manifest_provisioning"].items():
                    dest=stage/("reviewed-"+k)
                    require(cache_digest(v,dest)==packet["cache_sha256"][k],"cache changed")
                    frozen[k]=str(dest)
                frozen_bundles = []
                for i, row in enumerate(review["reviewed_bundles"]):
                    data = bundle_bytes(row)
                    dest = stage / f"reviewed-{i}.bundle"
                    with dest.open("xb") as file:
                        file.write(data)
                    frozen_bundles.append(dict(row, path=str(dest)))
                req.update(review,target_root=str(target),output_root=str(output),
                           manifest_provisioning=frozen,reviewed_bundles=frozen_bundles)
                path=stage/"request.json"; path.write_text(json.dumps(req),encoding="utf-8")
                require(sha(a.exe.read_bytes())==packet["executor_sha256"],"executor changed")
                proc=subprocess.run([str(a.exe.resolve()),"construct",MODEL,str(path)],
                                    capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=600,
                                    env={**os.environ,"COMPOSER_STAGE_TIMING":"1"})
                spans,stderr=split_stage_timing(proc.stderr)
                report["stage_timing"]=spans
                (a.output/"constructor.stderr.log").write_text(stderr[:262144],encoding="utf-8")
                if proc.returncode != 0:
                    report["runtime_failure"] = runtime_failure_evidence(packet["runtime_images"], stderr)
                require(proc.returncode==0,"native constructor failed")
                result=json.loads(proc.stdout)
                model=load(output,"polyglot-graph-model.json")
                verify_provisioning(model,evidence)
                observed_bundles = model["upstream_discovery"]["reviewed_offline_bundles"]
                require(sorted(observed_bundles, key=identity) ==
                        sorted(packet["reviewed_bundles"], key=identity),
                        "offline bundle evidence mismatch")
                verify_capsule_sources(output,evidence)
                with (output/"development-authorization.json").open("x",encoding="utf-8") as file:
                    json.dump({"scope":report["authorization_scope"],"owner":auth["owner"],"date":auth["date"],
                               "authorization_sha256":auth_hash,"reviews_sha256":packet["reviews_sha256"],
                               "cache_sha256":packet["cache_sha256"],"independent_release_certified":False},file,indent=2)
                candidate=dict(report,status="passed",proof={"result":result},model=model,retained_bundle="publication")
                raw=json.dumps(candidate,indent=2).encode()
                (stage/(NAME+".json")).write_bytes(raw)
                observed=audit(stage,NAME,{**packet,"raw_report_sha256":sha(raw)},f,edges)
                require(len(observed["component_outputs"])==10 and len(observed["node_outputs"])==10,"incomplete audit")
                for capsule,source in zip(observed["capsules"],evidence["candidates"],strict=True):
                    require(capsule["repository"].lower()==source["repository"].lower()
                            and capsule["commit"]==source["commit"]
                            and capsule["runtime_image_id"]==source["runtime_image_id"],"capsule identity mismatch")
                candidate["retained_bundle"]=retain_verified_bundle(output,a.output.resolve(),NAME)
                report=candidate
                report["audit_counts"]={"component_contracts":10,"graph_cases":5,"graph_node_outputs":10}
        except (ValueError,OSError,KeyError,TypeError,AssertionError,subprocess.TimeoutExpired) as exc:
            report["reason"]=str(exc)[:4000]
        (a.output/(NAME+".json")).write_text(json.dumps(report,indent=2),encoding="utf-8")
        print(report["status"],report.get("reason",""))
        return int(report["status"]!="passed")
    except (ValueError,OSError,KeyError,TypeError) as exc:
        print(str(exc)[:512],file=sys.stderr)
        return 1


if __name__=="__main__":
    raise SystemExit(main())
