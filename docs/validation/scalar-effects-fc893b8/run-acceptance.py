from pathlib import Path
import hashlib,json,shutil,subprocess,time
root=Path(__file__).resolve().parents[3]
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
exe=root/"trial-bin/composer-construct.exe"
binary_sha="5e1e9c5fb0fe3a055233f52836bb0a4a4b0bf47073a73a92dea81b98af0b55eb"
assert sha(exe)==binary_sha
expected={
"credit-counter":{"requirement.txt":"620e42d4d73d7d6c19ff2a94b498181dff52ad52d053252e60233858b1283ed0","initial.json":"6a73cf28650fedf0b76b0a09d49b9d8562c8a327ad66d54041618887468f534c","oracle.json":"2eab5d7381f6d64ddc55ec3efa3f0990ae31ce41d826fff3f15b214385169639"},
"preference-switch":{"requirement.txt":"cc0e4a76b20bea27f8c4a7690e37ad7bbf6c227cc4de638ddedba03f461c6a01","initial.json":"5acf3ff77b4420677b5923071f303facaba7a9273a346284a667a275df325146","oracle.json":"0d87ee6edf408b0a9bca695ab4df69ceeedb65654613963c8acb6f28787b7abe"}}
for n,hashes in expected.items():
    for f,h in hashes.items():assert sha(root/"docs/validation/scalar-effects-fc893b8/inputs"/n/f)==h
out=root/"scalar-acceptance";out.mkdir(exist_ok=False)
for attempt in (1,2):
    for name,hashes in reversed(list(expected.items())):
        d=out/f"round-{attempt}"/name;d.mkdir(parents=True)
        for f in hashes:shutil.copyfile(root/"docs/validation/scalar-effects-fc893b8/inputs"/name/f,d/f)
        r={"app":name,"round":attempt,"family":"scalar-state","model":"gemma3:4b","binary_sha256":binary_sha,"input_sha256":hashes,"published":False}
        start=time.monotonic();print("START",attempt,name,flush=True)
        try:
            p=subprocess.run([str(exe),"scalar","gemma3:4b",str(d/"requirement.txt"),str(d/"oracle.json"),str(d/"published"),str(d/"initial.json")],capture_output=True,timeout=120)
            (d/"stdout.json").write_bytes(p.stdout);(d/"stderr.txt").write_bytes(p.stderr)
            r["exit_code"]=p.returncode
            if p.returncode:raise RuntimeError(p.stderr.decode(errors="replace")[-1800:])
            proof=json.loads(p.stdout)
            assert proof["published"] and proof["application_bundle_verified"] and not proof["whole_architecture_verified"]
            rt=proof["runtime"]["runtime"]
            assert rt["http_cases"]==6 and rt["all_operations_exercised"] and rt["database_verified"] and rt["restart_verified"]
            assert proof["requirement_sha256"]==hashes["requirement.txt"]
            bundle=d/"published"
            assert sha(bundle/"scalar-model.json")==proof["model_sha256"] and sha(bundle/"architecture-plan.json")==proof["architecture_sha256"]
            for f,h in proof["runtime"]["source_sha256"].items():assert sha(bundle/"scalar-application"/f)==h
            r.update(published=True,verification=rt)
        except subprocess.TimeoutExpired as e:
            (d/"stderr.txt").write_bytes(e.stderr or b"");r["error"]="timeout"
        except Exception as e:r["error"]=str(e)
        r["bundle_exists"]=(d/"published").exists()
        r["elapsed_seconds"]=round(time.monotonic()-start,2)
        (d/"result.json").write_text(json.dumps(r,indent=2),encoding="utf-8")
        print(json.dumps(r),flush=True)
