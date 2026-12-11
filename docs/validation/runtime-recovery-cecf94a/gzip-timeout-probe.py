from pathlib import Path
import json,hashlib,re,subprocess,time
root=Path.cwd()
base="cecf94a00989e4ba79eded0ed0d3969fa22e3a35"
source=root/"docs/validation/full-variant-retest-fe37eaf/results.json"
report=json.loads(source.read_bytes())
run=report["full_round"]
row=next(c for c in run["cases"] if c["id"]=="rust-gzip")
assert row["status"]=="timeout"
terms=next(e["terms"] for e in row["events"] if e["event"]=="BENCH_TRACE")
assert len(terms)<=3
names=[]
def add(name):
    if len(names)<12 and re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,78}[a-z0-9])?",name) and name not in names:names.append(name)
for t in terms:add(t)
for t in terms:
    for w in t.split("-"):
        if len(w)>=3:add(w)
add("stage")
out=root/"gzip-timeout-probe.json";assert not out.exists()
proof={"base":base,"scope":"read-only replay of serial public registry retrieval phase after variant confirmation","source_sha256":hashlib.sha256(source.read_bytes()).hexdigest(),"prior_case_status":"timeout","prior_variant_metadata_confirmed":True,"requests":[]}
start=time.monotonic()
def save():
    proof["elapsed_seconds"]=round(time.monotonic()-start,3)
    out.write_text(json.dumps(proof,indent=2)+"\n",encoding="utf-8")
def probe(kind,term,url,params=()):
    # Same first-attempt curl options as Rust. No source or archive downloads.
    cmd=["curl.exe","--disable","--silent","--show-error","--proto","=https","--user-agent","Composer-Registry-Discovery/0.1" if kind=="exact" else "Composer-Public-Registry-Recovery/0.1","--connect-timeout","5","--max-time","20","--max-filesize","4194304" if kind=="exact" else "2097152","--write-out","\n%{http_code}",*params,"--",url]
    for attempt in range(1,3):
        t=time.monotonic()
        try:r=subprocess.run(cmd,capture_output=True,timeout=23)
        except subprocess.TimeoutExpired:
            proof["requests"].append({"kind":kind,"term":term,"attempt":attempt,"status":"process_timeout","elapsed_seconds":round(time.monotonic()-t,3)})
            save();return
        raw,_,code=r.stdout.rpartition(b"\n")
        status=code.decode("ascii",errors="replace")[:3]
        rec={"kind":kind,"term":term,"attempt":attempt,"curl_exit":r.returncode,"http":status,"elapsed_seconds":round(time.monotonic()-t,3),"body_sha256":hashlib.sha256(raw).hexdigest()}
        proof["requests"].append(rec);save();print(rec,flush=True)
        if attempt==1 and (r.returncode in (5,6,7,18,28,52,55,56) or (r.returncode==0 and status in ("408","429","500","502","503","504"))):
            time.sleep(1);continue
        break
for name in names:
    if time.monotonic()-start>90:break
    probe("exact",name,"https://crates.io/api/v1/crates/"+name)
for term in terms:
    if time.monotonic()-start>90:break
    probe("search",term,"https://crates.io/api/v1/crates",["--get","--data-urlencode","q="+term,"--data-urlencode","per_page=8"])
proof["requested_exact_probes"]=names
proof["requested_search_terms"]=terms
proof["all_logical_requests_attempted"]=len({(r["kind"],r["term"]) for r in proof["requests"]})==len(names)+len(terms)
save()
print("SUMMARY",proof["elapsed_seconds"],"requests",len(proof["requests"]),"complete",proof["all_logical_requests_attempted"],flush=True)
