import json, hashlib, re, urllib.request, time
from pathlib import Path
from collections import Counter
root=Path.cwd()
fixture=root/"docs/validation/unfamiliar-operation-discovery-cb9b5c6/frozen-cases.json"
digest="68ceab7e468a31c988b44d5a4984a0e21f58c4f7158c6ce29c1804babac38df7"
assert hashlib.sha256(fixture.read_bytes()).hexdigest()=="942d3c804ea39a3704917a134fcc55e8f30fb3a7173a68a9a417c3758eec7c24"
cases=json.loads(fixture.read_bytes())
source=(root/"crates/orchestration/src/registry_polyglot/recovery.rs").read_text(encoding="utf-8")
system=re.search(r'pub\(crate\) const CONTEXT_DISCOVERY_SEARCH: &str = "(.*?)";',source).group(1)
def api(path,body=None,timeout=20):
    req=urllib.request.Request("http://127.0.0.1:11434"+path,data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"})
    with urllib.request.urlopen(req,timeout=timeout) as r:return json.load(r)
assert any(m["name"]=="gemma3:4b" and m["digest"]==digest for m in api("/api/tags")["models"])
base={"type":"object","additionalProperties":False,"required":["search_terms"],"properties":{"search_terms":{"type":"array","minItems":1,"maxItems":3,"uniqueItems":True,"items":{"type":"string","maxLength":80}}}}
tight=json.loads(json.dumps(base))
tight["properties"]["search_terms"]["items"].update({"minLength":1,"pattern":"^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$"})
def categories(raw):
    try:d=json.loads(raw)
    except (ValueError,TypeError):return ["json"]
    if not isinstance(d,dict) or set(d)!={"search_terms"} or not isinstance(d["search_terms"],list) or not all(isinstance(x,str) for x in d["search_terms"]):return ["shape"]
    terms=d["search_terms"];bad=[]
    if not 1<=len(terms)<=3:bad.append("count")
    if len(set(terms))!=len(terms):bad.append("duplicate")
    for t in terms:
        if not 1<=len(t.encode())<=80:bad.append("length")
        if not re.fullmatch(r"[a-z0-9](?:[a-z0-9-]*[a-z0-9])?",t):bad.append("alphabet_or_boundary")
    return sorted(set(bad))
def main():
    out=root/"schema-probe-results.json"
    assert not out.exists()
    runs=[]
    start=time.monotonic()
    for mode,schema in (("original",base),("pattern",tight)):
        for c in cases:
            # no oracle fields in model input
            feedback=""
            attempts=[]
            for _ in range(3):
                try:
                    r=api("/api/chat",{"model":"gemma3:4b","stream":False,"think":False,"options":{"num_predict":128,"temperature":0},"format":schema,"messages":[{"role":"system","content":system},{"role":"user","content":json.dumps({"input":{"language":c["language"],"purpose":c["purpose"]},"validation_feedback":feedback},sort_keys=True,separators=(",",":"))}]})
                    raw=r["message"]["content"]
                except Exception as e:
                    attempts.append({"error":type(e).__name__})
                    break
                bad=categories(raw)
                # Only fixture prompts and bounded untrusted model output; no execution.
                attempts.append({"raw":raw[:2048],"categories":bad})
                if not bad:break
                feedback="invalid JSON schema" if bad==["json"] or bad==["shape"] else "invalid bounded public search keywords"
            row={"mode":mode,"id":c["id"],"language":c["language"],"attempts":attempts,"valid":bool(attempts and attempts[-1].get("categories")==[])}
            runs.append(row)
            out.write_text(json.dumps({"model_digest":digest,"fixture_sha256":hashlib.sha256(fixture.read_bytes()).hexdigest(),"elapsed":round(time.monotonic()-start,2),"runs":runs},indent=2),encoding="utf-8")
            print(mode,c["id"],row["valid"],attempts,flush=True)
            if attempts and "error" in attempts[-1]:
                print("STOP_ON_PROVIDER_FAILURE",flush=True)
                return
    print("SUMMARY",[(m,sum(r["valid"] for r in runs if r["mode"]==m),sum(r["mode"]==m for r in runs)) for m in ("original","pattern")],flush=True)
if __name__=="__main__":main()
