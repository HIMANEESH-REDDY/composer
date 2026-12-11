"""Real-model workflow inference, then independent execution on disposable generated services."""
import hashlib
import json
import queue
import sqlite3
import subprocess
import sys
import tempfile
import threading
import urllib.request
from contextlib import closing
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from infer_record_flow import infer_flow,ollama,NoRedirect
from verified_record_flow import execute_flow

CASES=[
 dict(name='stock', requirement='For every scanner record, first increase inventory by its delivered units, then set the availability flag. Do not clear inventory.',
  controlled="""State stock as integer.
State available as boolean.
Component receive.
Accept amount as integer.
Result as integer.
Update stock to add(stock,amount).
Return add(stock,amount).
End.
Component set_available.
Accept flag as boolean.
Result as boolean.
Update available to flag.
Return flag.
End.
Component clear_stock.
Result as integer.
Update stock to 0.
Return 0.
End.""",
  initial={'stock':4,'available':False},source={'units':'integer','ready':'boolean'},
  descriptions={'fields':{'units':'Delivered item quantity','ready':'Availability flag'},'operations':{'receive':'Increase inventory by amount','set_available':'Set availability to flag','clear_stock':'Clear all inventory'}},
  rows=[{'units':5,'ready':True},{'units':2,'ready':False}],
  expected_ops=[{'operation':'receive','arguments':{'amount':'units'}},{'operation':'set_available','arguments':{'flag':'ready'}}],
  expected=[{'stock':9,'available':False,'result':9},{'stock':9,'available':True,'result':True},{'stock':11,'available':True,'result':11},{'stock':11,'available':False,'result':False}], columns='stock,available',stored=(11,0)),
 dict(name='freight', requirement='For each freight measurement, first accumulate the parcel mass, then accumulate the shipping fee. Do not reset the totals.',
  controlled="""State mass_total as integer.
State fee_total as integer.
Component log_mass.
Accept amount as integer.
Result as integer.
Update mass_total to add(mass_total,amount).
Return add(mass_total,amount).
End.
Component log_fee.
Accept amount as integer.
Result as integer.
Update fee_total to add(fee_total,amount).
Return add(fee_total,amount).
End.
Component reset_totals.
Result as integer.
Update mass_total to 0.
Update fee_total to 0.
Return 0.
End.""",
  initial={'mass_total':10,'fee_total':100},source={'grams':'integer','cents':'integer'},
  descriptions={'fields':{'grams':'Parcel mass in grams','cents':'Shipping fee in cents'},'operations':{'log_mass':'Accumulate parcel mass in grams','log_fee':'Accumulate shipping fee in cents','reset_totals':'Reset both totals'}},
  rows=[{'grams':25,'cents':8},{'grams':40,'cents':17}],
  expected_ops=[{'operation':'log_mass','arguments':{'amount':'grams'}},{'operation':'log_fee','arguments':{'amount':'cents'}}],
  expected=[{'mass_total':35,'fee_total':100,'result':35},{'mass_total':35,'fee_total':108,'result':108},{'mass_total':75,'fee_total':108,'result':75},{'mass_total':75,'fee_total':125,'result':125}],columns='mass_total,fee_total',stored=(75,125))]


def run_case(f,exe,propose):
    with tempfile.TemporaryDirectory(prefix='composer-inferred-flow-') as tmp:
        root=Path(tmp);req=root/'requirement.txt';initial=root/'initial.json'
        req.write_text(f['controlled'],encoding='utf-8');initial.write_text(json.dumps(f['initial']),encoding='utf-8')
        draft=json.loads(subprocess.check_output([str(exe),str(req),str(initial)],timeout=30))
        assert draft['execution_authorized'] is False and draft['independently_verified'] is False
        assert set(draft['files'])=={'server.py','client.mts','openapi.json','schema.sql','schema.json','component_0.py','component_1.py','component_2.py'}
        catalog=json.loads(draft['files']['openapi.json'])
        def capture(system,payload,schema):
            raw=propose(system,payload,schema)
            print(json.dumps({'case':f['name'],'proposal':raw}),flush=True)
            return raw
        result=infer_flow(f['requirement'],f['source'],catalog,f['descriptions'],capture)
        assert result['execution_authorized'] is False and result['independently_verified'] is False
        plan=result['plan']
        if plan['operations']!=f['expected_ops']:
            raise AssertionError('independent mapping/order mismatch: '+json.dumps(plan['operations']))
        for name,src in draft['files'].items():(root/name).write_text(src,encoding='utf-8')
        db=root/'state.sqlite'
        with open(root/'stderr.log','w',encoding='utf-8') as err:
            child=subprocess.Popen([sys.executable,'-B',str(root/'server.py'),'--database',str(db)],cwd=root,stdout=subprocess.PIPE,stderr=err,text=True)
            q=queue.Queue();threading.Thread(target=lambda:q.put(child.stdout.readline()),daemon=True).start()
            try:
                port=int(q.get(timeout=15));assert 1<=port<=65535
                opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
                def invoke(path,payload):
                    req=urllib.request.Request(f'http://127.0.0.1:{port}'+path,data=json.dumps(payload).encode(),headers={'Content-Type':'application/json'},method='POST')
                    with opener.open(req,timeout=5) as response:
                        assert response.status==200
                        data=response.read(65537);assert len(data)<=65536
                        return json.loads(data)
                trace=execute_flow(plan,catalog,f['rows'],lambda v:v,invoke)
                assert [e['response'] for e in trace['trace']]==f['expected']
            finally:
                if child.poll() is None:child.terminate();child.wait(timeout=10)
                child.stdout.close()
        with closing(sqlite3.connect(db)) as conn:
            assert conn.execute('SELECT '+f['columns']+' FROM application_state').fetchall()==[f['stored']]
        return {'case':f['name'],'passed':True,'mapping_and_order':True,'http_assertions':4,'independent_database_state':True}


def main():
    exe=Path(sys.argv[1]).resolve(strict=True);model=sys.argv[2];propose=ollama(model)
    print('CLI_SHA256',hashlib.sha256(exe.read_bytes()).hexdigest(),'MODEL',model,flush=True)
    passed=0
    for f in CASES:
        try:
            print(json.dumps(run_case(f,exe,propose)),flush=True);passed+=1
        except Exception as exc:
            print(json.dumps({'case':f['name'],'passed':False,'error':str(exc)}),flush=True)
    print(f'LIVE INFERRED FLOW {passed}/{len(CASES)}',flush=True)
    return int(passed!=len(CASES))
if __name__=='__main__':raise SystemExit(main())
