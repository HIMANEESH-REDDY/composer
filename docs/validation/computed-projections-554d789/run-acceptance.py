import hashlib,json,subprocess,sys,time,shutil
from pathlib import Path
root=Path(__file__).resolve().parents[3]
sys.path.insert(0,str(root/"scripts"))
from publish_relational import publish
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
bins=root/"trial-bin"
hashes={"composer-infer-relational-computed":"2fc6654e9bdc9731e861c6d94a3790752e35b2c365a9892c2c36edddd3c81729","composer-relational-computed":"65178ea99bed12bab34c10aa274844175551fb25a432ad842eadedebb915d1d3","composer-infer-relational-typed":"4b47371a298523eba84c1afaabc68b9f1c632af4a42078ad19b86b2788176bdf","composer-relational":"a9d0f7f1c32bed963500340803b7e80aef73daf3a0191adcc47c0725a33daa4d"}
for n,h in hashes.items():assert sha(bins/(n+".exe"))==h
original=[]
oldroot=root/"docs/validation/stable-requirement-relational-12b3057"
holdout=root/"docs/validation/relationship-role-experiments-20261208/holdout-inputs"
purpose=root/"docs/validation/purpose-audit-c83950d"
for n in ["pantry-distribution","garden-care","museum-catalog","tool-stock","weather-notebook","tutoring-schedule","workshop-register"]:
    if n=="workshop-register":
        src=root/"docs/validation/typed-declarations-2972b26/fresh-inputs/workshop-register"
        r=json.loads((purpose/"fresh"/n/"result.json").read_text())
    else:
        src=(oldroot if n in ["pantry-distribution","garden-care","museum-catalog"] else holdout)/n
        r=json.loads((purpose/"regression"/n/"result.json").read_text())
    original.append((n,src,r["requirement_sha256"],r["oracle_sha256"],False))
fresh=[("panel-measurements",root/"docs/validation/computed-projections-554d789/fresh-inputs/panel-measurements","7c4eb82bed2a2fcd094d38355602a67dc6da59780c23ed6303bcc1add9331f7b","cae60af29ba58e9db66509c97341d2b045fce0bdf0e605559d785dc0b117e635",True),("resource-balances",root/"docs/validation/computed-projections-554d789/fresh-inputs/resource-balances","72c53151d64f7e05af6ad4b05a1715f61baf88e4c3ed554651db36951e249100","576f0c852aacd6f7fd8a8b6fe06a6dbc07de7a8251b48cb52dc4bf12bedd0868",True)]
for n,src,rh,oh,_ in fresh+original:
    assert sha(src/"requirement.txt")==rh and sha(src/"oracle.json")==oh,n
out=root/"computed-acceptance";out.mkdir(exist_ok=False)
model="gemma3:4b"
for cohort,items in [("computed-1",fresh),("regression-1",original),("computed-2",fresh)]:
    for n,src,rh,oh,computed in items:
        d=out/cohort/n;d.mkdir(parents=True)
        for f in ["requirement.txt","oracle.json"]:shutil.copyfile(src/f,d/f)
        req=d/"requirement.txt";oracle=d/"oracle.json"
        suffix="computed" if computed else "typed"
        infer=bins/f"composer-infer-relational-{suffix}.exe"
        compiler=bins/("composer-relational-computed.exe" if computed else "composer-relational.exe")
        r={"app":n,"cohort":cohort,"model":model,"requirement_sha256":rh,"oracle_sha256":oh,"oracle_cases":len(json.loads(oracle.read_text())["cases"]),"published":False,"infer_sha256":sha(infer),"compiler_sha256":sha(compiler)}
        start=time.monotonic();print("START",cohort,n,flush=True)
        try:
            p=subprocess.run([str(infer),model,str(req)],capture_output=True,timeout=120)
            (d/"inference.stdout").write_bytes(p.stdout);(d/"inference.stderr").write_bytes(p.stderr)
            r["inference_exit"]=p.returncode
            if p.returncode:raise RuntimeError("inference rejected: "+p.stderr.decode(errors="replace")[-1500:])
            v=json.loads(p.stdout)
            assert v["draft"]["independently_verified"] is False and v["draft"]["execution_authorized"] is False
            assert sha(req)==rh==v["source_sha256"] and sha(oracle)==oh
            mp=d/"inferred-model.json";mp.write_text(json.dumps(v["model"],indent=2),encoding="utf-8")
            r["stage"]="publication_verification"
            proof=publish(compiler,mp,oracle,d/"published")
            r.update(published=True,verification=proof)
        except subprocess.TimeoutExpired as e:
            r.update(error="inference timeout",stage="inference_timeout")
            (d/"inference.stdout").write_bytes(e.stdout or b"");(d/"inference.stderr").write_bytes(e.stderr or b"")
        except Exception as e:r.update(error=str(e),stage=r.get("stage","inference"))
        r["elapsed_seconds"]=round(time.monotonic()-start,2)
        (d/"result.json").write_text(json.dumps(r,indent=2),encoding="utf-8")
        print(json.dumps(r),flush=True)
controls=out/"negative-controls";controls.mkdir()
tests=[("division","Manage panels (integer id, integer width, integer height). Compute area for panels as width divided by height. Call the resource panels."),("noninteger","Manage panels (integer id, text width, integer height). Compute area for panels as width times height. Call the resource panels."),("collision","Manage panels (integer id, integer width, integer height). Compute width for panels as width times height. Call the resource panels."),("arbitrary","Manage panels (integer id, integer width, integer height). Calculate area from width and height. Call the resource panels.")]
for n,req in tests:
    d=controls/n;d.mkdir();path=d/"requirement.txt";path.write_text(req,encoding="utf-8")
    p=subprocess.run([str(bins/"composer-infer-relational-computed.exe"),model,str(path)],capture_output=True,timeout=30)
    (d/"stderr.txt").write_bytes(p.stderr)
    r={"control":n,"exit_code":p.returncode,"rejected":p.returncode!=0,"requirement_sha256":sha(path)}
    (d/"result.json").write_text(json.dumps(r,indent=2),encoding="utf-8");print(json.dumps(r),flush=True)
