"""Independent live acceptance of inferred output-dependent and conditional graphs."""
import hashlib,json,queue,sqlite3,subprocess,sys,tempfile,threading,urllib.request
from pathlib import Path
from contextlib import closing
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from infer_dependency_graph import infer_graph
from infer_record_flow import ollama,NoRedirect
from verified_dependency_graph import execute_graph

CASES=[dict(name='measurement',requirement='For each measurement, calculate twice the raw reading, then store the calculated result, not the raw reading.',controlled="""State total as integer.
Component calculate.
Accept reading as integer.
Result as integer.
Return add(reading,reading).
End.
Component store.
Accept value as integer.
Result as integer.
Update total to add(total,value).
Return add(total,value).
End.""",initial={'total':5},source={'raw':'integer'},descriptions={'fields':{'raw':'Raw measurement'},'operations':{'calculate':{'description':'Calculate double the reading','outputs':{'result':'Doubled reading'}},'store':{'description':'Accumulate calculated measurement','outputs':{}}}},rows=[{'raw':3},{'raw':7}],nodes=[{'operation':'calculate','arguments':{'reading':'input.raw'},'when':None},{'operation':'store','arguments':{'value':'calculate.result'},'when':None}],expected=[('calculate',{'reading':3},{'total':5,'result':6}),('store',{'value':6},{'total':11,'result':11}),('calculate',{'reading':7},{'total':11,'result':14}),('store',{'value':14},{'total':25,'result':25})],columns='total',stored=(25,)),dict(name='quality',requirement='Inspect each sample. If the inspection returns true, record an accepted sample. Otherwise record a rejected sample. Exactly one of these two operations must run per sample.',controlled="""State accepted as integer.
State rejected as integer.
Component inspect.
Accept score as integer.
Result as boolean.
Return gt(score,0).
End.
Component accept_sample.
Result as integer.
Update accepted to add(accepted,1).
Return add(accepted,1).
End.
Component reject_sample.
Result as integer.
Update rejected to add(rejected,1).
Return add(rejected,1).
End.""",initial={'accepted':0,'rejected':0},source={'score':'integer'},descriptions={'fields':{'score':'Sample score'},'operations':{'inspect':{'description':'Inspect sample; true means accepted','outputs':{'result':'Boolean inspection decision'}},'accept_sample':{'description':'Record one accepted sample','outputs':{}},'reject_sample':{'description':'Record one rejected sample','outputs':{}}}},rows=[{'score':5},{'score':0},{'score':-2}],nodes=[{'operation':'inspect','arguments':{'score':'input.score'},'when':None},{'operation':'accept_sample','arguments':{},'when':{'ref':'inspect.result','equals':True}},{'operation':'reject_sample','arguments':{},'when':{'ref':'inspect.result','equals':False}}],expected=[('inspect',{'score':5},{'accepted':0,'rejected':0,'result':True}),('accept_sample',{}, {'accepted':1,'rejected':0,'result':1}),('inspect',{'score':0},{'accepted':1,'rejected':0,'result':False}),('reject_sample',{}, {'accepted':1,'rejected':1,'result':1}),('inspect',{'score':-2},{'accepted':1,'rejected':1,'result':False}),('reject_sample',{}, {'accepted':1,'rejected':2,'result':2})],columns='accepted,rejected',stored=(1,2))]

def run(f,exe,propose):
    with tempfile.TemporaryDirectory(prefix='composer-live-graph-') as tmp:
        root=Path(tmp);req=root/'requirement.txt';init=root/'initial.json';req.write_text(f['controlled'],encoding='utf-8');init.write_text(json.dumps(f['initial']),encoding='utf-8')
        draft=json.loads(subprocess.check_output([str(exe),str(req),str(init)],timeout=30))
        assert draft['execution_authorized'] is False and draft['independently_verified'] is False
        assert set(draft['files'])=={'server.py','client.mts','schema.sql','schema.json','openapi.json'}|{f'component_{i}.py' for i in range(len(f['descriptions']['operations']))}
        catalog=json.loads(draft['files']['openapi.json'])
        def capture(s,p,fmt):
            raw=propose(s,p,fmt);print(json.dumps({'case':f['name'],'proposal':raw}),flush=True);return raw
        result=infer_graph(f['requirement'],f['source'],catalog,f['descriptions'],capture)
        assert not result['execution_authorized'] and not result['independently_verified']
        assert result['plan']['nodes']==f['nodes'],result['plan']['nodes']
        for name,src in draft['files'].items():(root/name).write_text(src,encoding='utf-8')
        db=root/'state.sqlite'
        with open(root/'stderr.log','w',encoding='utf-8') as err:
            child=subprocess.Popen([sys.executable,'-B',str(root/'server.py'),'--database',str(db)],cwd=root,stdout=subprocess.PIPE,stderr=err,text=True)
            q=queue.Queue();threading.Thread(target=lambda:q.put(child.stdout.readline()),daemon=True).start()
            try:
                port=int(q.get(timeout=15));assert 1<=port<=65535
                opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
                def invoke(path,body):
                    request=urllib.request.Request(f'http://127.0.0.1:{port}'+path,data=json.dumps(body).encode(),headers={'Content-Type':'application/json'},method='POST')
                    with opener.open(request,timeout=5) as response:
                        assert response.status==200;raw=response.read(65537);assert len(raw)<=65536;return json.loads(raw)
                proof=execute_graph(result['plan'],catalog,list(f['descriptions']['operations']),f['rows'],invoke)
                called=[(e['operation'],e['request'],e['response']) for e in proof['trace'] if e['status']=='called']
                assert json.dumps(called,sort_keys=True)==json.dumps(f['expected'],sort_keys=True),called
                assert sum(e['status']=='skipped' for e in proof['trace'])==len(f['rows'])*len(f['nodes'])-len(f['expected'])
            finally:
                if child.poll() is None:child.terminate();child.wait(timeout=10)
                child.stdout.close()
        with closing(sqlite3.connect(db)) as conn:assert conn.execute('SELECT '+f['columns']+' FROM application_state').fetchall()==[f['stored']]
        return {'case':f['name'],'passed':True,'http_assertions':len(f['expected']),'database_state':True}

def main():
    exe=Path(sys.argv[1]).resolve(strict=True);model=sys.argv[2];propose=ollama(model);passed=0
    print('CLI_SHA256',hashlib.sha256(exe.read_bytes()).hexdigest(),'MODEL',model,flush=True)
    for f in CASES:
        try:print(json.dumps(run(f,exe,propose)),flush=True);passed+=1
        except Exception as exc:print(json.dumps({'case':f['name'],'passed':False,'error':str(exc)}),flush=True)
    print(f'LIVE DEPENDENCY GRAPHS {passed}/{len(CASES)}',flush=True);return int(passed!=len(CASES))
if __name__=='__main__':raise SystemExit(main())
