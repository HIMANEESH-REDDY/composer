from pathlib import Path
import subprocess,json,hashlib,urllib.parse,time
root=Path.cwd()
d=json.loads((root/"docs/validation/html-trial-h13-result-20261208/discovery-diagnostic.json").read_bytes())["discovery"]
queries=[x["query"] for x in d["attempted_queries"]]
# Additional variants generated solely from the retained interface description and query terms.
words=d["reviewed_description"].lower().split()
extra=[words[0]+" "+words[words.index("for")+1],words[words.index("for")+1]+" "+words[0]]
queries=list(dict.fromkeys(queries+extra))
results=[]
for q in queries:
    t=time.monotonic()
    p=subprocess.run(["curl.exe","--disable","--silent","--show-error","--proto","=https","--connect-timeout","4","--max-time","12","--max-filesize","1048576","--", "https://registry.npmjs.org/-/v1/search?"+urllib.parse.urlencode({"text":q,"size":50})],capture_output=True,timeout=15)
    if p.returncode:
        results.append({"query":q,"exit":p.returncode})
        continue
    j=json.loads(p.stdout)
    names=[x["package"]["name"] for x in j["objects"]]
    result={"query":q,"names":names,"response_sha256":hashlib.sha256(p.stdout).hexdigest(),"seconds":round(time.monotonic()-t,3)}
    results.append(result)
    print(q,"rows",len(names),"first8",names[:8],"wrapper ranks",[(i+1,n) for i,n in enumerate(names) if n=="jstransformer-escape-html"],flush=True)
out=root/"h13-registry-replay.json"
assert not out.exists()
out.write_text(json.dumps({"source":"retained H13 queries plus operation and purpose-context head permutations","size":50,"rows":results},indent=2),encoding="utf-8")
