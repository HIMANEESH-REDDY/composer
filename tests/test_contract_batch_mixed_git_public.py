"""Mixed registry/Git closure test on a pinned public target.

The test adds an existing Git dependency to a disposable target copy;
the batch discovers two registry capabilities while verifying the Git tree.
No autonomous discovery of a new Git-only API is claimed.
"""
import json, tempfile, shutil
from pathlib import Path
from test_pinned_public_multifile import CACHE,TARGET_REPOS,cli,clone_exact,run
from test_contract_driven_public import INVENTORY,REVIEWED_PINS
from test_contract_driven_multicapability_public import snapshot
from test_contract_batch_public import PINS as BASE_PINS
from test_contract_batch_workspace_public import PLAN as BASE_PLAN,SIMILARITY,MACRO,FIRST,SECOND
REV="1e4326df5972eb4a0ced66cb3b67fa0c5aca8493"
TREE="3b3cb7b45cfb483df4dff14daa17fc2140efc3ff"
URL="https://github.com/rayon-rs/either.git"
SOURCE=f"git+{URL}?rev={REV}#{REV}"
def main():
    run("docker","image","inspect","rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-mixed-git-batch-") as tmp:
        root=Path(tmp);original=root/"original";reviewed=root/"reviewed"
        url,sha=TARGET_REPOS["cfg-if"];clone_exact(url,sha,original)
        clone_exact(URL,REV,reviewed)
        assert run("git","-C",str(reviewed),"rev-parse","HEAD^{tree}").stdout.strip()==TREE
        original_before=snapshot(original)
        target=root/"target";shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
        manifest=target/"Cargo.toml"
        manifest.write_text(manifest.read_text().replace("[dependencies]",f'[dependencies]\neither = {{ git = "{URL}", rev = "{REV}", default-features = false }}',1),encoding="utf-8")
        (target/FIRST).write_text(SIMILARITY.replace("thiserror::","cfg_if::"),encoding="utf-8")
        (target/SECOND).write_text(MACRO.replace("thiserror::","cfg_if::"),encoding="utf-8")
        before=snapshot(target)
        fetch=root/"fetch";shutil.copytree(target,fetch)
        m=fetch/"Cargo.toml";m.write_text(m.read_text().replace("[dependencies]",'[dependencies]\nstrsim = "=0.11.1"\nhex-literal = "=1.1.0"',1),encoding="utf-8")
        run("cargo","fetch","--manifest-path",str(m),timeout=180)
        plan=root/"plan.json";plan.write_text(json.dumps(BASE_PLAN),encoding="utf-8")
        pins={k:v for k,v in REVIEWED_PINS.items() if k.startswith(("strsim@","hex-literal@"))}
        pins["rustc-std-workspace-core@1.0.1"]=BASE_PINS["rustc-std-workspace-core@1.0.1"]
        inventory=root/"inventory.json"
        def args(out):
            return ["compose-discovered-batch",str(target),"--plan",str(plan),"--inventory",str(inventory),"--output",str(out),"--registry-cache",str(CACHE),"--git-cache",str(CACHE.parent/"git"),"--license-reviewed","--exclude-owner","KUNDURUHIMANEESHREDDY"]
        def write(tree):
            inventory.write_text(json.dumps(dict(schema_version=2,approved_sources=INVENTORY,archive_sha256=pins,git_tree_pins={SOURCE:tree})),encoding="utf-8")
        write("0"*40);out=root/"bad"
        bad=cli(*args(out),require_success=False,timeout=720)
        assert bad.returncode!=0 and not out.exists()
        assert "commit/tree differs" in bad.stderr,bad.stderr[-4000:]
        assert snapshot(target)==before and not list(root.glob(".composer-contract-batch-*.tmp"))
        print("CONTROL wrong_git_tree_refused",flush=True)
        write(TREE);out=root/"good"
        report=json.loads(cli(*args(out),timeout=720).stdout)
        assert report["completed"] and report["integrations_verified"]==2
        final=report["steps"][1]["verification"];closure=final["strict_registry_closure"]
        assert len(closure["git_packages"])==1 and closure["git_packages"][0]["reviewed_tree"]==TREE
        assert closure["git_packages"][0]["commit"]==REV and closure["git_packages"][0]["matched_files"]>0
        assert snapshot(target)==before and snapshot(original)==original_before
        assert all((out/k).read_bytes()==before[k] for k in (FIRST,SECOND))
        print("EVIDENCE_JSON "+json.dumps({"target":url,"target_sha":sha,"git_package":closure["git_packages"][0],"registry_packages":len(closure["registry_packages"]),"all_contracts_passed":True,"wrong_tree_rejected":True,"original_preserved":True,"scope":"Existing pinned Git dependency with two newly discovered registry APIs"}),flush=True)
if __name__=="__main__":
    main()
