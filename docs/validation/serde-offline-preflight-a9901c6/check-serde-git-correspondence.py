from pathlib import Path
import json,hashlib,subprocess,tarfile,io
root=Path.cwd()
inp=Path.home()/"composer-release-followup-bbaaad6/serde-review-inputs"
review=json.loads((inp/"review.json").read_bytes())
rev="0233d417233589e5429d6235cacdb93d738d543a"
def fetch(url):
    p=subprocess.run(["curl.exe","--disable","--silent","--show-error","--fail","--proto","=https","--connect-timeout","5","--max-time","20","--max-filesize","4194304","-H","User-Agent: Composer-Review/1.0","--",url],capture_output=True,timeout=24,check=True)
    return json.loads(p.stdout),hashlib.sha256(p.stdout).hexdigest()
commit,ch=fetch("https://api.github.com/repos/serde-rs/serde/git/commits/"+rev)
assert commit["sha"]==rev
tree,th=fetch("https://api.github.com/repos/serde-rs/serde/git/trees/"+commit["tree"]["sha"]+"?recursive=1")
assert tree["sha"]==commit["tree"]["sha"] and tree["truncated"] is False
blobs={x["path"]:x["sha"] for x in tree["tree"] if x["type"]=="blob" and x["mode"]=="100644"}
results=[]
for row in review["candidate_family"]:
    n=row["name"];a=inp/f"{n}-1.0.230.crate"
    assert hashlib.sha256(a.read_bytes()).hexdigest()==row["new_archive_sha256"]
    with tarfile.open(a,"r:gz") as t:
        data={m.name.split("/",1)[1]:t.extractfile(m).read() for m in t.getmembers() if m.isfile()}
    files=[]
    for rel,b in sorted(data.items()):
        if not (rel.endswith(".rs") or rel=="Cargo.toml.orig"):continue
        name="Cargo.toml" if rel=="Cargo.toml.orig" else rel
        options=[n+"/"+name]
        if n=="serde" and name.startswith("src/core/"):
            options.append("serde_core/src/"+name[len("src/core/"):])
        h=hashlib.sha1(b"blob "+str(len(b)).encode()+b"\0"+b).hexdigest()
        matches=[p for p in options if blobs.get(p)==h]
        files.append({"archive_path":rel,"blob_sha1":h,"matching_upstream_paths":matches})
    result={"package":n,"checked_files":len(files),"matched":sum(bool(f["matching_upstream_paths"]) for f in files),"files":files}
    results.append(result);print(n,result["matched"],"/",len(files),"unmatched",[f["archive_path"] for f in files if not f["matching_upstream_paths"]],flush=True)
out=root/"serde-source-correspondence.json"
assert not out.exists()
out.write_bytes((json.dumps({"scope":"archive Rust files and original manifests compared with exact claimed public Git tree; generated Cargo manifests not claimed identical; advisory only","commit":rev,"commit_response_sha256":ch,"tree_sha":tree["sha"],"tree_response_sha256":th,"packages":results,"execution_authorized":False},indent=2)+"\n").encode())
