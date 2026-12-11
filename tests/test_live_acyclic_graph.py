"""Real-model acceptance of independent branches feeding a shared consumer."""
import json,sys,hashlib
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from infer_acyclic_graph import infer_acyclic
from infer_record_flow import ollama
import test_live_inferred_dependency_graph as live
from test_live_multilevel_graph import node,desc

live.infer_graph=infer_acyclic
CASES=[dict(name='assessment_fanin',requirement='For each record, double the numeric score and independently invert the blocked flag. Then credit the doubled score only when the inverted flag is true. Calculate the score first, then the permission, then credit using both returned results.',controlled="""State total as integer.
Component double_score.
Accept score as integer.
Result as integer.
Return add(score,score).
End.
Component allowed.
Accept blocked as boolean.
Result as boolean.
Return not(blocked).
End.
Component credit.
Accept amount as integer.
Accept enabled as boolean.
Result as integer.
Update total to if(enabled,add(total,amount),total).
Return if(enabled,add(total,amount),total).
End.""",initial={'total':0},source={'raw':'integer','blocked':'boolean'},descriptions={'fields':{'raw':'Raw score','blocked':'Blocked flag'},'operations':{'double_score':desc('Double raw score',{'result':'Doubled score'}),'allowed':desc('Invert blocked flag',{'result':'Permission to credit'}),'credit':desc('Credit doubled score when allowed')}},rows=[{'raw':4,'blocked':False},{'raw':7,'blocked':True}],nodes=[node('double_score',{'score':'input.raw'}),node('allowed',{'blocked':'input.blocked'}),node('credit',{'amount':'double_score.result','enabled':'allowed.result'})],expected=[('double_score',{'score':4},{'total':0,'result':8}),('allowed',{'blocked':False},{'total':0,'result':True}),('credit',{'amount':8,'enabled':True},{'total':8,'result':8}),('double_score',{'score':7},{'total':8,'result':14}),('allowed',{'blocked':True},{'total':8,'result':False}),('credit',{'amount':14,'enabled':False},{'total':8,'result':8})],columns='total',stored=(8,))]

def main():
    exe=Path(sys.argv[1]).resolve(strict=True);model=sys.argv[2];propose=ollama(model);passed=0
    print('CLI_SHA256',hashlib.sha256(exe.read_bytes()).hexdigest(),'MODEL',model,flush=True)
    for f in CASES:
        try:print(json.dumps(live.run(f,exe,propose)),flush=True);passed+=1
        except Exception as exc:print(json.dumps({'case':f['name'],'passed':False,'error':str(exc)}),flush=True)
    print(f'LIVE ACYCLIC {passed}/{len(CASES)}',flush=True);return int(passed!=len(CASES))
if __name__=='__main__':raise SystemExit(main())
