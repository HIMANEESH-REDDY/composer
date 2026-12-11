"""Read-only retrieval diagnostics. No installation, execution or authorization."""
from pathlib import Path
import json,re,hashlib,subprocess,time,urllib.parse
ROOT=Path.cwd()
BASE="6e2cfd3ba5cc1e0b6a9afc77a6d119dad0617c41"
EVIDENCE=ROOT/"docs/validation/identity-discovery-25535fe/results.json"
FIXTURE=ROOT/"docs/validation/unfamiliar-operation-discovery-cb9b5c6/frozen-cases.json"
sha=lambda b:hashlib.sha256(b).hexdigest()
assert sha(FIXTURE.read_bytes())=="942d3c804ea39a3704917a134fcc55e8f30fb3a7173a68a9a417c3758eec7c24"
cases={c["id"]:c for c in json.loads(FIXTURE.read_bytes())}
baseline=json.loads(EVIDENCE.read_bytes())["live_round"]["cases"]
word=re.compile(r"[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\Z")
def variants(language,purpose,terms,hypotheses):
    """Bounded orthographic hypotheses, never an alias table."""
    result=[]
    def add(t):
        if len(result)<8 and len(t)<=80 and word.fullmatch(t) and t not in terms and t not in hypotheses and t not in result:
            result.append(t)
    for h in hypotheses:
        if h.startswith(language+"-"):add(h[len(language)+1:])
    for term in terms:
        chunks=term.split("-")
        if len(chunks)==2:
            add("-".join(reversed(chunks)))
            add("".join(chunks))
    vocab={w for term in terms for w in term.split("-")}
    source=re.findall(r"[a-z0-9]+",purpose.lower())
    for a,b in zip(source,source[1:]):
        if a in vocab and b in vocab and len(a)>=3 and len(b)>=3:
            add(a+b);add(b+"-"+a)
    return result
def get(url):
    r=subprocess.run(["curl.exe","--disable","--silent","--show-error","--proto","=https","--user-agent","Composer-Registry-Discovery/0.1","--connect-timeout","4","--max-time","9","--max-filesize","2097152","--write-out","\n%{http_code}",url],capture_output=True,timeout=12)
    if r.returncode:return {"status":"transport_failed","exit":r.returncode}
    raw,_,code=r.stdout.rpartition(b"\n")
    try:status=int(code)
    except ValueError:return {"status":"invalid_http"}
    if status!=200:return {"status":"http_"+str(status)}
    try:data=json.loads(raw)
    except ValueError:return {"status":"invalid_json"}
    return {"status":"ok","data":data,"response_sha256":sha(raw)}
def lookup(lang,name):
    if lang=="rust":
        url="https://crates.io/api/v1/crates/"+name
    elif lang=="javascript":
        url="https://registry.npmjs.org/"+name+"/latest"
    elif lang=="python":
        url="https://pypi.org/pypi/"+name+"/json"
    else:raise ValueError(lang)
    r=get(url)
    if r["status"]!="ok":return {"name":name,**r}
    data=r.pop("data")
    if lang=="rust":
        obj=data.get("crate",{});actual=obj.get("id");version=obj.get("max_stable_version");description=obj.get("description")
    elif lang=="javascript":
        actual=data.get("name");version=data.get("version");description=data.get("description")
    else:
        obj=data.get("info",{});actual=obj.get("name");version=obj.get("version");description=obj.get("summary")
        if isinstance(actual,str):actual=re.sub(r"[-_.]+","-",actual.lower())
    status="confirmed" if actual==name and isinstance(version,str) and re.fullmatch(r"\d+(?:\.\d+){1,3}",version) else "identity_or_version_mismatch"
    return {"name":name,**r,"status":status,"actual":actual,"version":version,"description":str(description or "")[:240]}
def go_queries(terms):
    return list(dict.fromkeys(" ".join(t.split("-")) for t in terms))[:3]
def main():
    assert variants("rust","process text",["hash-digest"],["rust-sample"])==["sample","digest-hash","hashdigest"]
    assert variants("javascript","convert plain case text",["plain-text","case-conversion"],[])==["text-plain","plaintext","conversion-case","caseconversion","plaincase","case-plain","casetext","text-case"]
    assert variants("rust","unrelated",["test"],["../sample"])==[]
    out=ROOT/"retrieval-variant-results.json";assert not out.exists()
    results=[];start=time.monotonic()
    def save():
        out.write_text(json.dumps({"base":BASE,"fixture_sha256":sha(FIXTURE.read_bytes()),"baseline_sha256":sha(EVIDENCE.read_bytes()),"elapsed_seconds":round(time.monotonic()-start,2),"cases":results},indent=2),encoding="utf-8")
    for row in baseline:
        if row["status"]!="failed":continue
        c=cases[row["id"]];lang=c["language"]
        trace=next(e for e in row["events"] if e["event"]=="BENCH_TRACE")
        terms=trace["terms"]
        hypotheses=next((e["names"] for e in row["events"] if e["event"]=="BENCH_HYPOTHESES"),[])
        # Target is not used to generate queries or decide which results to fetch.
        probes=[]
        if lang=="go":
            for term in go_queries(terms):
                q=urllib.parse.urlencode({"q":term+" in:name,description language:Go archived:false","sort":"stars","per_page":8})
                r=get("https://api.github.com/search/repositories?"+q)
                if r["status"]=="ok":
                    data=r.pop("data")
                    names=["github.com/"+i["full_name"] for i in data.get("items",[])[:8] if isinstance(i.get("full_name"),str)]
                    r["names"]=names
                probes.append({"query":term,**r})
                if r["status"] in ("http_403","http_429"):break
                time.sleep(1)
            hits=[n for p in probes for n in p.get("names",[])]
            result={"id":c["id"],"language":lang,"probes":probes,"candidate_identities":hits,"target_in_pool":c["expected"] in hits,"exact_metadata_confirmed":False}
        else:
            for name in variants(lang,c["purpose"],terms,hypotheses):
                probes.append(lookup(lang,name))
            hits=[p["name"] for p in probes if p["status"]=="confirmed"]
            result={"id":c["id"],"language":lang,"probes":probes,"candidate_identities":hits,"target_in_pool":c["expected"] in hits,"exact_metadata_confirmed":c["expected"] in hits}
        result["expected"]=c["expected"]
        results.append(result);save()
        print(c["id"],"target_in_pool",result["target_in_pool"],"exact",result["exact_metadata_confirmed"],"probes",[(p.get("name",p.get("query")),p["status"]) for p in probes],flush=True)
    print("SUMMARY",len(results),sum(r["target_in_pool"] for r in results),sum(r["exact_metadata_confirmed"] for r in results),flush=True)
if __name__=="__main__":main()
