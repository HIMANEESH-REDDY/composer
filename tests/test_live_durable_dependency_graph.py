"""Kill a coordinator after a committed mutation, restart service, replay graph."""
import hashlib,json,os,queue,sqlite3,subprocess,sys,tempfile,threading,urllib.error,urllib.request
from contextlib import closing
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from durable_dependency_graph import execute_durable
from infer_acyclic_graph import infer_acyclic
from infer_record_flow import ollama,NoRedirect
from test_live_acyclic_graph import CASES


def client(port):
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    def invoke(path,body,key=None):
        headers={'Content-Type':'application/json'}
        if key is not None:headers['Idempotency-Key']=key
        req=urllib.request.Request(f'http://127.0.0.1:{port}'+path,data=json.dumps(body).encode(),headers=headers,method='POST')
        with opener.open(req,timeout=5) as r:
            assert r.status==200;raw=r.read(65537);assert len(raw)<=65536;return json.loads(raw)
    return invoke


def worker(root,port,crash):
    cfg=json.loads((root/'intent.json').read_text(encoding='utf-8'));invoke=client(port);count=0
    def call(path,body,key):
        nonlocal count
        result=invoke(path,body,key);count+=1
        if count==crash:os._exit(77)
        return result
    print(json.dumps(execute_durable(**cfg,journal=root/'coordinator.sqlite',invoke=call)),flush=True)


def inspect(db):
    with closing(sqlite3.connect(db)) as c:
        return c.execute('SELECT total FROM application_state').fetchall(),c.execute('SELECT request_key,route,request,response FROM composer_requests ORDER BY request_key').fetchall()


def start(root,db):
    child=subprocess.Popen([sys.executable,'-B',str(root/'server.py'),'--database',str(db),'--durable-workflow'],cwd=root,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    q=queue.Queue();threading.Thread(target=lambda:q.put(child.stdout.readline()),daemon=True).start()
    try:
        port=int(q.get(timeout=15));assert 1<=port<=65535;return child,port
    except BaseException:
        if child.poll() is None:child.terminate();child.wait(timeout=10)
        raise RuntimeError('startup failed: '+child.stderr.read())


def stop(child):
    if child.poll() is None:child.terminate();child.wait(timeout=10)
    child.stdout.close();child.stderr.close()


def main():
    exe=Path(sys.argv[1]).resolve(strict=True);model=sys.argv[2];f=CASES[0]
    print('CLI_SHA256',hashlib.sha256(exe.read_bytes()).hexdigest(),'MODEL',model,flush=True)
    with tempfile.TemporaryDirectory(prefix='composer-durable-live-') as tmp:
        root=Path(tmp);req=root/'requirement.txt';init=root/'initial.json';req.write_text(f['controlled'],encoding='utf-8');init.write_text(json.dumps(f['initial']),encoding='utf-8')
        draft=json.loads(subprocess.check_output([str(exe),str(req),str(init)],timeout=30))
        assert not draft['execution_authorized'] and not draft['independently_verified']
        assert set(draft['files'])=={'server.py','client.mts','schema.sql','schema.json','openapi.json','component_0.py','component_1.py','component_2.py'}
        for name,src in draft['files'].items():(root/name).write_text(src,encoding='utf-8')
        catalog=json.loads(draft['files']['openapi.json'])
        proposal=infer_acyclic(f['requirement'],f['source'],catalog,f['descriptions'],ollama(model))
        assert proposal['plan']['nodes']==f['nodes'],proposal['plan']
        cfg={'plan':proposal['plan'],'openapi':catalog,'approved':list(f['descriptions']['operations']),'records':f['rows'],'service_identity':'disposable-test-db'}
        (root/'intent.json').write_text(json.dumps(cfg),encoding='utf-8');db=root/'state.sqlite'
        def run(port,crash):return subprocess.run([sys.executable,'-B',str(Path(__file__).resolve()),'--worker',str(root),str(port),str(crash)],capture_output=True,text=True,timeout=30)
        child,port=start(root,db)
        try:
            p=run(port,3);assert p.returncode==77,(p.returncode,p.stdout,p.stderr)
            state,receipts=inspect(db);assert state==[(8,)] and len(receipts)==3,(state,receipts)
            print('CRASH: three committed operations, total=8, coordinator exited 77',flush=True)
        finally:stop(child)
        child,port=start(root,db)
        try:
            p=run(port,0);assert p.returncode==0,p.stderr;proof=json.loads(p.stdout)
            actual=[(x['operation'],x['request'],x['response']) for x in proof['trace']]
            assert json.dumps(actual,sort_keys=True)==json.dumps(f['expected'],sort_keys=True),actual
            state,receipts=inspect(db);assert state==[(8,)] and len(receipts)==6
            p=run(port,0);assert p.returncode==0,p.stderr;assert json.loads(p.stdout)==proof
            assert inspect(db)==(state,receipts)
            key,route,request,_=next(r for r in receipts if r[1]=='/api/credit' and json.loads(r[2])['enabled'])
            wrong=json.loads(request);wrong['amount']+=1
            try:client(port)(route,wrong,key)
            except urllib.error.HTTPError as e:assert e.code==409
            else:raise AssertionError('conflicting payload accepted')
            try:client(port)(route,json.loads(request))
            except urllib.error.HTTPError as e:assert e.code==400
            else:raise AssertionError('missing key accepted')
            changed=dict(cfg);changed['records']=[{'raw':99,'blocked':False}]
            try:execute_durable(**changed,journal=root/'coordinator.sqlite',invoke=lambda *a:(_ for _ in ()).throw(AssertionError('changed intent invoked service')))
            except ValueError:pass
            else:raise AssertionError('changed intent accepted')
            assert inspect(db)==(state,receipts)
            print('RECOVERY: six exact HTTP results, six unique durable receipts, total=8, repeat replay unchanged, conflicting key and changed intent rejected',flush=True)
        finally:stop(child)
    print('LIVE DURABLE GRAPH PASS',flush=True)
if __name__=='__main__':
    if sys.argv[1]=='--worker':worker(Path(sys.argv[2]),int(sys.argv[3]),int(sys.argv[4]))
    else:main()
