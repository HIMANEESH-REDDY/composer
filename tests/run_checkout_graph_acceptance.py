import json, pathlib, hashlib, subprocess, tempfile, time, uuid, copy
P=pathlib.Path
repo=P(__file__).resolve().parents[1]
root=P(tempfile.mkdtemp(prefix='checkout-',dir=str(repo.parent)))
print('TEST_ROOT',root,flush=True)
exe=repo/'target/debug/composer-polyglot.exe'
def save(p,v): p.write_text(json.dumps(v,indent=2),encoding='utf-8')
def sha(p): return hashlib.sha256(p.read_bytes()).hexdigest()
def case(i,o): return dict(input=i,expected_output=o)
sources=[
('cart','python','main.py','import json,sys\nx=json.load(sys.stdin)\nprint(json.dumps({"subtotal":sum(r["price"]*r["qty"] for r in x["items"]),"weight":sum(r["weight"]*r["qty"] for r in x["items"])}))\n',case({'items':[{'price':200,'qty':3,'weight':2}]},{'subtotal':600,'weight':6})),
('discount','java_script','main.js','const x=JSON.parse(require("fs").readFileSync(0,"utf8")); const discount=x.subtotal>=10000?Math.floor(x.subtotal/10):0; console.log(JSON.stringify({net:x.subtotal-discount,discount}));\n',case({'subtotal':10000},{'net':9000,'discount':1000})),
('tax','python','main.py','import json,sys\nx=json.load(sys.stdin)\nprint(json.dumps({"tax":(x["net"]*18+50)//100}))\n',case({'net':9999},{'tax':1800})),
('shipping','java_script','main.js','const x=JSON.parse(require("fs").readFileSync(0,"utf8")); console.log(JSON.stringify({shipping:x.subtotal>=20000?0:300+Math.max(0,x.weight-2)*50}));\n',case({'subtotal':1000,'weight':5},{'shipping':450})),
('invoice','python','main.py','import json,sys\nx=json.load(sys.stdin)\nprint(json.dumps({"total":x["net"]+x["tax"]+x["shipping"]}))\n',case({'net':9000,'tax':1620,'shipping':350},{'total':10970}))]
images={'python':'sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7','java_script':'sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694'}
components=[]
for name,lang,entry,source,contract in sources:
    cap=root/name; (cap/'source').mkdir(parents=True); (cap/'licenses').mkdir()
    (cap/'source'/entry).write_bytes(source.encode())
    (cap/'licenses'/'LICENSE-MIT').write_bytes((repo/'LICENSE-MIT').read_bytes())
    files=[]
    for src,dest,kind in [(entry,'source/'+entry,'source'),('LICENSE-MIT','licenses/LICENSE-MIT','license_evidence')]:
        p=cap/dest;files.append(dict(source_path=src,capsule_path=dest,file_kind=kind,size_bytes=p.stat().st_size,sha256=sha(p)))
    save(cap/'manifest.json',dict(schema_version=1,capsule_id=str(uuid.uuid4()),capability_id=name,description='Authored checkout test fixture: '+name,created_at_unix=int(time.time()),source_repository_url=None,source_commit_sha=None,source_tree_sha=None,dependency_closure_strategy='conservative_file_dependency_closure',files=files,included_source_files=[entry],included_symbol_ids=[],external_or_unresolved_imports=[],unfollowed_symbol_references=[],license_evidence_files=['LICENSE-MIT'],license_review_required=True,boundary_warnings=['First-party authored fixture; no external repository provenance claimed.']))
    components.append(dict(capsule_root=str(cap),language=lang,entrypoint=entry,runtime_image_id=images[lang],contract_cases=[contract]))
def node(n,bindings):
    return dict(component=n,depends_on=sorted(set(x[0] for x in bindings)),fields=[dict(predecessor=i,field=f,target=t) for i,f,t in bindings])
graph=[node(0,[]),node(1,[(0,'subtotal','subtotal')]),node(2,[(1,'net','net')]),node(3,[(0,'subtotal','subtotal'),(0,'weight','weight')]),node(4,[(1,'net','net'),(2,'tax','tax'),(3,'shipping','shipping')])]
def line(p,q,w): return dict(price=p,qty=q,weight=w)
def vector(items,subtotal,weight,net,discount,tax,shipping,total):
    return case({'0':{'items':items}},{'0':{'subtotal':subtotal,'weight':weight},'1':{'net':net,'discount':discount},'2':{'tax':tax},'3':{'shipping':shipping},'4':{'total':total}})
vectors=[
vector([line(1250,2,1),line(499,3,2)],3997,8,3997,0,719,600,5316),
vector([line(9999,1,1)],9999,1,9999,0,1800,300,12099),
vector([line(5000,2,2)],10000,4,9000,1000,1620,400,11020),
vector([line(9999,2,2)],19998,4,17999,1999,3240,400,21639),
vector([line(10000,2,3)],20000,6,18000,2000,3240,0,21240),
vector([],0,0,0,0,0,300,300)]
target=root/'target';target.mkdir();(target/'README.md').write_text('Checkout invoice fixture. All amounts are integer minor currency units.',encoding='utf-8')
spec=dict(components=components,pipeline_cases=vectors,target_root=str(target),output_root=str(root/'published'),license_reviewed=True)
save(root/'graph.json',graph);save(root/'spec.json',spec)
def run(label,s):
    p=root/(label+'.json');save(p,s)
    start=time.monotonic()
    r=subprocess.run([str(exe),'--spec',str(p),'--graph',str(root/'graph.json')],capture_output=True,text=True,encoding='utf-8',errors='replace',timeout=180)
    (root/(label+'.stdout')).write_text(r.stdout,encoding='utf-8');(root/(label+'.stderr')).write_text(r.stderr,encoding='utf-8')
    print(label,'exit',r.returncode,'seconds',round(time.monotonic()-start,3),flush=True)
    if r.returncode:print(r.stderr[-2000:],flush=True)
    return r
r=run('positive',spec)
if r.returncode: raise SystemExit(r.returncode)
proof=json.loads(r.stdout); print('PROOF',json.dumps({k:v for k,v in proof.items() if k!='graph_evidence'}),flush=True)
base=root/'published'/'.composer'/'polyglot'
observed=[]
for j,v in enumerate(vectors,1):
    values={str(i):json.loads((base/'components'/n[0]/f'graph-{j}-node-{i}'/'output.json').read_text(encoding='utf-8')) for i,n in enumerate(sources)}
    assert values==v['expected_output'],(j,values)
    observed.append(values)
print('ACTUAL_NODE_OUTPUTS',json.dumps(observed),flush=True)
bad=copy.deepcopy(spec);bad['output_root']=str(root/'refused');bad['pipeline_cases']=copy.deepcopy(vectors[:1]);bad['pipeline_cases'][0]['expected_output']['4']['total']+=1
n=run('negative',bad)
assert n.returncode!=0 and not (root/'refused').exists()
summary=dict(scope='new authored 5-component checkout graph; not autonomous discovery',components=5,graph_cases=6,node_outputs_verified=30,observed=observed,positive_exit=r.returncode,negative_exit=n.returncode,negative_publication_refused=True,published=True,executor_sha256=sha(exe),evidence_sha256=sha(base/'evidence.json'),spec_sha256=sha(root/'spec.json'),graph_sha256=sha(root/'graph.json'))
save(root/'summary.json',summary);print('SUMMARY',json.dumps(summary),flush=True)
