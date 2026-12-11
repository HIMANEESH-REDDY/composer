"""Live mixed-language graph acceptance; reviewed pins and caches, independent contracts."""
import hashlib,importlib.util,json,subprocess,sys,tempfile,urllib.request
from pathlib import Path
from test_live_discovered_dependency_graph import field,case,slot
from test_live_library_provisioning import npm_prefetch
root=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("manifest",root/"scripts/provision-discovered-manifest.py")
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
p=m.p
pins=[("un33k/python-slugify","cb0539e97077c66f8b9d080d87ac294c5072540b","pyproject.toml","python"),("ycjcl868/wordcount","841da1d0796b1b6fa8b24e029f4fd6462d944018","package.json","npm")]
def fetch(url,limit):
    with urllib.request.urlopen(url,timeout=20) as response:
        data=response.read(limit+1)
    assert len(data)<=limit
    return data
def caches(work):
    result={}
    for repo,pin,filename,eco in pins:
        manifest=work/("manifest-"+eco);manifest.mkdir()
        (manifest/filename).write_bytes(fetch(f"https://raw.githubusercontent.com/{repo}/{pin}/{filename}",131072))
        req,evidence=m.static_requirements(eco,manifest)
        print("MANIFEST",eco,req,evidence["sha256"],flush=True)
        cache=work/("cache-"+eco);cache.mkdir()
        if eco=="python":
            assert req=={"text-unidecode":">=1.3"}
            meta=json.loads(fetch("https://pypi.org/pypi/text-unidecode/1.3/json",262144))
            wheel=next(x for x in meta["urls"] if x["filename"].endswith("py2.py3-none-any.whl"))
            assert wheel["url"].startswith("https://files.pythonhosted.org/") and Path(wheel["filename"]).name==wheel["filename"]
            data=fetch(wheel["url"],2097152)
            assert hashlib.sha256(data).hexdigest()==wheel["digests"]["sha256"]
            (cache/wheel["filename"]).write_bytes(data);p.resolver.inspect_wheelhouse(cache)
        else:
            assert req=={"word-regex":"^0.1.0"}
            npm_prefetch(work,cache,req)
        result[eco]=str(cache)
    return result

def main():
    with tempfile.TemporaryDirectory(prefix="composer-cross-registry-") as tmp:
        work=Path(tmp)
        target=work/"target";target.mkdir()
        (target/"README.md").write_text("URL slug analytics",encoding="utf-8")
        samples=[("Hello World","hello-world",2),("Caf\u00e9","cafe",1),("","",0),("Two more words","two-more-words",3),("Alpha","alpha",1)]
        text=field("text","text","source text")
        slug=field("slug","text","normalized URL slug")
        count=field("count","integer","word count")
        slots=[slot("Slugify text into a URL slug",[text],[slug],[case({"text":s},{"slug":v}) for s,v,n in samples[:3]]),slot("Count words in plain text",[text],[count],[case({"text":v},{"count":n}) for s,v,n in samples[:3]])]
        slots[0]["required_language"]="Python";slots[1]["required_language"]="JavaScript"
        cache=caches(work)
        req={"requirement":"Build a Python slugifier and a JavaScript word counter. The word counter depends on the slugifier. Convert input text into a URL slug, then count its words.",
             "slots":slots,"graph_cases":[case({"0":{"text":s}},{"0":{"slug":v},"1":{"count":n}}) for s,v,n in samples],
             "target_root":str(target),"output_root":str(work/"output"),"allow_single_runtime":False,
             "python_image_id":p.docker("image","inspect","python:3.13-slim","--format","{{.Id}}"),
             "node_image_id":p.docker("image","inspect","node:22-alpine","--format","{{.Id}}"),
             "approved_sources":[{"repository":f"https://github.com/{repo}.git","commit":pin,"license_reviewed":True} for repo,pin,_,_ in pins],
             "manifest_provisioning":{"python_cache":cache["python"],"npm_cache":cache["npm"]},
             "excluded_owners":["KUNDURUHIMANEESHREDDY"]}
        request=work/"request.json";request.write_text(json.dumps(req),encoding="utf-8")
        print("RUNNING MIXED GRAPH",flush=True)
        proc=subprocess.run([str(Path(sys.argv[1]).resolve(strict=True)),"construct","qwen2.5:3b-instruct",str(request)],capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=600)
        if proc.returncode:
            print("FAIL",proc.stderr[-5000:],flush=True);assert not (work/"output").exists();return 1
        proof={"result":json.loads(proc.stdout)};Path(sys.argv[2]).write_text(json.dumps(proof,indent=2),encoding="utf-8")
        rt=proof["result"]["runtime"]
        assert proof["result"]["published"] and rt["polyglot_verified"] and rt["runtime_family_count"]==2
        assert rt["component_count"]==2 and rt["graph_cases_passed"]==5 and rt["all_graph_node_outputs_independently_verified"]
        assert [c["contract_cases_passed"] for c in rt["graph_evidence"]["components"]]==[3,3]
        model=json.loads((work/"output/polyglot-graph-model.json").read_text(encoding="utf-8"))
        evidence=model["upstream_discovery"]["manifest_provisioning"]
        assert len(evidence)==2 and all(x["dependency_requirements_inferred_from_static_manifest"] and x["manifest_requirements"] for x in evidence)
        Path(sys.argv[2]).with_suffix(".model.json").write_text(json.dumps(model,indent=2),encoding="utf-8")
        print("PASS MIXED GRAPH",json.dumps(rt),flush=True);return 0
if __name__=="__main__":raise SystemExit(main())
