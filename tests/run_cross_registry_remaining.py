"""Run nine previously specified benchmark fixtures; no automatic source approval."""
import argparse,json,subprocess,tempfile,time,hashlib
import datetime, os, re, stat
from contextlib import nullcontext
from pathlib import Path
from test_live_discovered_dependency_graph import field,case,slot
def _regular(path, directory=False):
    info = path.lstat()
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    return kind(info.st_mode) and not getattr(info, "st_file_attributes", 0) & 0x400


def cache_digest(cache, snapshot=None):
    """Hash a bounded, link-free cache; optionally copy the exact bytes to a trial."""
    cache = Path(cache)
    if not cache.is_absolute() or not _regular(cache, True):
        raise ValueError("absolute regular cache directory required")
    entries, total = [], 0
    if snapshot is not None:
        snapshot.mkdir()
    def walk_error(error):
        raise error
    directory_count = 0
    for base, directories, files in os.walk(cache, followlinks=False, onerror=walk_error):
        directory_count += len(directories)
        if directory_count > 12000:
            raise ValueError("cache directory budget exceeded")
        base = Path(base)
        for name in directories:
            if not _regular(base / name, True):
                raise ValueError("linked cache directory refused")
        for name in sorted(files):
            path = base / name
            if not _regular(path):
                raise ValueError("linked cache file refused")
            relative = path.relative_to(cache)
            size = path.stat().st_size
            total += size
            if len(entries) >= 12000 or total > 256 * 1024 * 1024:
                raise ValueError("cache exceeds review budget")
            digest = hashlib.sha256()
            count = 0
            dest = snapshot / relative if snapshot is not None else None
            if dest is not None:
                dest.parent.mkdir(parents=True, exist_ok=True)
            with path.open("rb") as src:
                with (dest.open("xb") if dest is not None else nullcontext()) as dst:
                    while chunk := src.read(1024 * 1024):
                        count += len(chunk)
                        if count > size:
                            raise ValueError("cache changed during snapshot")
                        digest.update(chunk)
                        if dst is not None:
                            dst.write(chunk)
            if count != size:
                raise ValueError("cache changed during snapshot")
            entries.append([relative.as_posix(), digest.hexdigest()])
    # Empty cache is a valid snapshot for a slot with no runtime dependencies;
    # the existing provisioner still rejects an empty required dependency cache.
    return hashlib.sha256(json.dumps(sorted(entries), separators=(",", ":"), ensure_ascii=True).encode()).hexdigest()


def read_owner_authorization(path, review_bytes):
    raw = path.read_bytes()
    auth = json.loads(raw)
    required = {"scope", "owner", "decision", "date", "reviews_sha256", "evidence", "cache_sha256"}
    if not isinstance(auth, dict) or set(auth) != required:
        raise ValueError("invalid owner authorization fields")
    if auth["scope"] != "owner-authorized-development" or auth["decision"] != "authorize-isolated-development":
        raise ValueError("explicit owner development authorization required")
    for key, limit in (("owner", 128), ("evidence", 4096)):
        if not isinstance(auth[key], str) or not auth[key].strip() or len(auth[key]) > limit:
            raise ValueError("missing or invalid owner review attestation")
    if not isinstance(auth["date"], str):
        raise ValueError("invalid authorization date")
    datetime.date.fromisoformat(auth["date"])
    if auth["reviews_sha256"] != hashlib.sha256(review_bytes).hexdigest():
        raise ValueError("review file hash mismatch")
    if not isinstance(auth["cache_sha256"], dict):
        raise ValueError("reviewed cache digests required")
    return auth, hashlib.sha256(raw).hexdigest()


def retain_verified_bundle(output, report_root, name):
    """Move an already accepted publication out of the temporary trial."""
    if not output.is_dir() or output.is_symlink():
        raise ValueError("verified publication is missing or not a directory")
    bundles = report_root / "bundles"
    bundles.mkdir(exist_ok=True)
    # Unique container avoids replacing a previous successful trial.
    destination = Path(tempfile.mkdtemp(prefix=name+"-", dir=bundles))
    try:
        published = destination / "published"
        output.rename(published)
        return published.relative_to(report_root).as_posix()
    except OSError:
        destination.rmdir()
        raise

STAGE_PREFIX = "COMPOSER_STAGE_TIMING "
STAGES = {"model_api","architecture_inference","atomic_publication","discovery","graph_binding",
          "source_acquisition","source_analysis","dependency_provisioning","candidate_selection",
          "materialization","component_preflight","graph_verification","pinned_source_inspection","callable_preflight"}

def split_stage_timing(stderr):
    if isinstance(stderr, bytes):
        stderr=stderr.decode("utf-8",errors="replace")
    events, other=[], []
    for line in (stderr or "").splitlines(keepends=True):
        if line.startswith(STAGE_PREFIX) and len(line)<=256 and len(events)<4096:
            try:
                event=json.loads(line[len(STAGE_PREFIX):])
                if (isinstance(event,dict) and set(event)=={"stage","elapsed_ms","ok"}
                    and event["stage"] in STAGES and type(event["elapsed_ms"]) is int
                    and 0<=event["elapsed_ms"]<=86400000 and type(event["ok"]) is bool):
                    events.append(event)
                    continue
            except (ValueError,TypeError):
                pass
        other.append(line)
    return events,"".join(other)

def main():
    ap=argparse.ArgumentParser();ap.add_argument("exe",type=Path);ap.add_argument("output",type=Path)
    ap.add_argument("--reviews",type=Path);ap.add_argument("--case",action="append")
    ap.add_argument("--retain-bundles",action="store_true",help="Retain publications only after all construction assertions pass")
    ap.add_argument("--owner-authorization",type=Path,help="Explicit owner attestation for isolated development only; not release certification")
    args=ap.parse_args()
    if (args.retain_bundles or args.owner_authorization) and not args.reviews:ap.error("retention and owner authorization require --reviews")
    rows=json.loads(Path(__file__).with_name("cross_registry_remaining_cases.json").read_text(encoding="utf-8"))
    component_edges=json.loads(Path(__file__).with_name("cross_registry_remaining_component_edges.json").read_text(encoding="utf-8"))
    review_bytes=args.reviews.read_bytes() if args.reviews else b"{}"
    reviews=json.loads(review_bytes)
    authorization=None
    if args.owner_authorization:
        authorization, authorization_sha256=read_owner_authorization(args.owner_authorization, review_bytes)
    scope="owner-authorized-development" if authorization else ("externally-reviewed-development" if args.reviews else "discovery-only")
    args.output.mkdir(parents=True,exist_ok=True)
    totals={}
    for name,lang,d1,d2,f1,f2,f3,f4,samples in rows:
        if args.case and name not in args.case:continue
        lang2="Python" if lang=="JavaScript" else "JavaScript"
        def s(d,fi,fo,pairs,language):
            r=slot(d,[field(*fi,d)],[field(*fo,"Result of: "+d)],[case({fi[0]:x},{fo[0]:y}) for x,y in pairs]);r["required_language"]=language;return r
        req={"requirement":f"Build a {lang} producer and a {lang2} consumer. Producer: {d1}. Consumer: {d2}. The consumer depends on the producer and uses its result as its input.",
             "slots":[s(d1,f1,f2,[(x,y) for x,y,z in samples[:3]],lang),s(d2,f3,f4,[(y,z) for x,y,z in samples[:3]],lang2)],
             "graph_cases":[case({"0":{f1[0]:x}},{"0":{f2[0]:y},"1":{f4[0]:z}}) for x,y,z in samples],"allow_single_runtime":False}
        extra_cases=component_edges.get(name,[[],[]])
        if len(extra_cases)!=len(req["slots"]):raise ValueError("invalid independent component edge inventory")
        for component,extra in zip(req["slots"],extra_cases):
            component["contract_cases"].extend(extra)
        start=time.monotonic()
        timing_events=[]
        # Retention moves on the same filesystem after acceptance; default
        # discovery/construction still uses the system temporary directory.
        with tempfile.TemporaryDirectory(prefix="composer-nine-",dir=args.output.resolve() if args.retain_bundles else None) as tmp:
            root=Path(tmp);target=root/"target";target.mkdir();output=root/"output"
            (target/"README.md").write_text(req["requirement"],encoding="utf-8")
            req.update(target_root=str(target),output_root=str(output),python_image_id="",node_image_id="",approved_sources=[])
            mode="graph" if args.reviews else "discover"
            print(name,"starting",mode,flush=True)
            try:
                if mode=="graph":
                    if name not in reviews:raise ValueError("exact reviewed approvals and caches not supplied")
                    req.update(**{k:reviews[name][k] for k in ("python_image_id","node_image_id","approved_sources","manifest_provisioning")})
                    if authorization:
                        approvals=req["approved_sources"]
                        if not isinstance(approvals, list) or not approvals:
                            raise ValueError("owner-reviewed exact source approvals required")
                        if any(not isinstance(a, dict) or a.get("license_reviewed") is not True
                               or not isinstance(a.get("commit"), str) or not re.fullmatch(r"[0-9a-fA-F]{40}", a["commit"])
                               for a in approvals):
                            raise ValueError("owner-reviewed exact source and license required")
                        digests=authorization["cache_sha256"].get(name)
                        if not isinstance(digests, dict) or set(digests) != {"python_cache","npm_cache"}:
                            raise ValueError("exact reviewed cache digests required")
                        original=req["manifest_provisioning"]
                        frozen={}
                        for key in ("python_cache","npm_cache"):
                            snapshot=root/("reviewed-"+key)
                            if cache_digest(original[key], snapshot)!=digests[key]:
                                raise ValueError("reviewed cache digest mismatch")
                            frozen[key]=str(snapshot)
                        req["manifest_provisioning"]=frozen
                path=root/"request.json";path.write_text(json.dumps(req),encoding="utf-8")
                proc=subprocess.run([str(args.exe.resolve()),"discover" if mode=="discover" else "construct","qwen2.5:3b-instruct",str(path)],capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=600,env={**os.environ,"COMPOSER_STAGE_TIMING":"1"})
                timing_events, non_timing_stderr=split_stage_timing(proc.stderr)
                if proc.returncode:
                    # Keep bounded failure evidence separately from the short report reason.
                    (args.output/(name+".stderr.log")).write_text(non_timing_stderr[:262144],encoding="utf-8")
                    raise ValueError(non_timing_stderr[:4000])
                result=json.loads(proc.stdout);proof={"result":result}
                if mode=="discover":
                    assert result["discovery_only"] and not result["execution_authorized"] and not output.exists()
                    record={"status":"discovered","proof":proof}
                else:
                    rt=result["runtime"];assert result["published"] and rt["polyglot_verified"] and rt["runtime_family_count"]==2 and rt["graph_cases_passed"]==5 and rt["all_graph_node_outputs_independently_verified"]
                    assert rt["component_count"]==2 and [c["contract_cases_passed"] for c in rt["graph_evidence"]["components"]]==[len(s["contract_cases"]) for s in req["slots"]]
                    model=json.loads((output/"polyglot-graph-model.json").read_text(encoding="utf-8"))
                    manifests=model["upstream_discovery"]["manifest_provisioning"]
                    assert len(manifests)==2 and all(v["dependency_requirements_inferred_from_static_manifest"] for v in manifests) and any(v["manifest_requirements"] for v in manifests)
                    record={"status":"passed","proof":proof,"model":model}
                    if authorization:
                        with (output/"development-authorization.json").open("x", encoding="utf-8") as f:
                            json.dump({"scope":scope,"owner":authorization["owner"],"date":authorization["date"],
                                       "authorization_sha256":authorization_sha256,"reviews_sha256":authorization["reviews_sha256"],
                                       "cache_sha256":authorization["cache_sha256"][name],
                                       "independent_release_certified":False}, f, indent=2)
                    if args.retain_bundles:
                        record["retained_bundle"]=retain_verified_bundle(output,args.output.resolve(),name)
            except (ValueError,AssertionError,OSError,KeyError,subprocess.TimeoutExpired) as exc:
                if isinstance(exc,subprocess.TimeoutExpired):
                    timing_events, _ = split_stage_timing(exc.stderr)
                record={"status":"failed","reason":str(exc)[:4000],"output_exists":output.exists()}
        record["stage_timing"]={"scope":"completed native spans; inclusive, nested durations are not additive","events":timing_events}
        record["authorization_scope"]=scope
        record["independent_release_certified"]=False
        if authorization:
            record["owner_authorization_sha256"]=authorization_sha256
        record["elapsed_seconds"]=round(time.monotonic()-start,3);record["fixture_sha256"]=hashlib.sha256(json.dumps([name,lang,d1,d2,f1,f2,f3,f4,samples],sort_keys=True).encode()).hexdigest()
        record["component_contract_sha256"]=hashlib.sha256(json.dumps([s["contract_cases"] for s in req["slots"]],sort_keys=True).encode()).hexdigest()
        (args.output/(name+".json")).write_text(json.dumps(record,indent=2),encoding="utf-8")
        status=record["status"];totals[status]=totals.get(status,0)+1
        (args.output/"summary.json").write_text(json.dumps({"mode":mode,"authorization_scope":scope,"independent_release_certified":False,"completed":sum(totals.values()),"totals":totals,"live_applications_verified":totals.get("passed",0)},indent=2),encoding="utf-8")
        print(name,status,flush=True)
    return 0 if totals.get("passed" if args.reviews else "discovered",0)==sum(totals.values()) else 1
if __name__=="__main__":raise SystemExit(main())
