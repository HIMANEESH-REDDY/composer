from pathlib import Path
import json,hashlib,subprocess,concurrent.futures
root=Path.cwd()
pinfile=root/"tests/fixtures/thiserror-workspace-registry-pins.json"
pins=json.loads(pinfile.read_bytes())
assert len(pins)==34
def path(n):
    if len(n)==1:return "1/"+n
    if len(n)==2:return "2/"+n
    if len(n)==3:return "3/"+n[0]+"/"+n
    return n[:2]+"/"+n[2:4]+"/"+n
def query(item):
    key,digest=item
    name,ver=key.rsplit("@",1)
    result={"package":key,"expected_sha256":digest}
    try:
        p=subprocess.run(["curl.exe","--disable","--silent","--show-error","--fail","--proto","=https","--connect-timeout","4","--max-time","12","--max-filesize","4194304","--","https://index.crates.io/"+path(name)],capture_output=True,timeout=15)
        if p.returncode:
            return dict(result,status="metadata_error",curl_exit=p.returncode)
        rows=[json.loads(line) for line in p.stdout.splitlines() if line.strip()]
        r=next((r for r in rows if r["vers"]==ver),None)
        if r is None:return dict(result,status="exact_version_missing")
        result.update(status="yanked" if r["yanked"] else "available",checksum_matches=r["cksum"]==digest,index_response_sha256=hashlib.sha256(p.stdout).hexdigest())
        if not result["checksum_matches"]:result["status"]="checksum_mismatch"
        if r["yanked"]:
            # Metadata candidates only, no review/consent or dependency selection.
            result["non_yanked_candidates"]=[{"version":v["vers"],"checksum":v["cksum"],"rust_version":v.get("rust_version"),"dependencies":v["deps"]} for v in rows if not v["yanked"] and "-" not in v["vers"]][-2:]
        return result
    except (OSError,ValueError,subprocess.TimeoutExpired) as e:
        return dict(result,status="metadata_error",error_type=type(e).__name__)
with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
    results=list(pool.map(query,sorted(pins.items())))
for r in results:print(r["package"],r["status"],r.get("checksum_matches"),flush=True)
out=root/"workspace-pin-audit.json"
assert not out.exists()
out.write_bytes((json.dumps({"fixture_sha256":hashlib.sha256(pinfile.read_bytes()).hexdigest(),"scope":"read-only registry metadata; no version changes or source execution; candidate replacements unreviewed","rows":results},indent=2)+"\n").encode())
print("AUDIT_COUNTS",{status:sum(r["status"]==status for r in results) for status in sorted({r["status"] for r in results})},flush=True)
