"""Held-out multilevel graph acceptance using existing generated HTTP fixture runner."""
import json,sys,hashlib
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from infer_multilevel_graph import infer_multilevel
from infer_record_flow import ollama
import test_live_inferred_dependency_graph as live

# Only fixture construction and independent expected behavior are reused.
live.infer_graph=infer_multilevel

def node(op,args,when=None):return {'operation':op,'arguments':args,'when':when}
def g(ref,b):return {'ref':ref,'equals':b}
def desc(text,outputs=None):return {'description':text,'outputs':outputs or {}}
CASES=[dict(name='calibration_chain',requirement='For every sensor reading, double the raw reading, then add one to the doubled value, then accumulate the adjusted value. Each stage must consume the preceding returned value, not the original reading.',controlled="""State total as integer.
Component amplify.
Accept reading as integer.
Result as integer.
Return add(reading,reading).
End.
Component calibrate.
Accept value as integer.
Result as integer.
Return add(value,1).
End.
Component accumulate.
Accept amount as integer.
Result as integer.
Update total to add(total,amount).
Return add(total,amount).
End.""",initial={'total':0},source={'raw':'integer'},descriptions={'fields':{'raw':'Raw sensor reading'},'operations':{'amplify':desc('Double raw sensor reading',{'result':'Doubled reading'}),'calibrate':desc('Add one to the doubled reading',{'result':'Adjusted reading'}),'accumulate':desc('Accumulate adjusted reading')}},rows=[{'raw':2},{'raw':4}],nodes=[node('amplify',{'reading':'input.raw'}),node('calibrate',{'value':'amplify.result'}),node('accumulate',{'amount':'calibrate.result'})],expected=[('amplify',{'reading':2},{'total':0,'result':4}),('calibrate',{'value':4},{'total':0,'result':5}),('accumulate',{'amount':5},{'total':5,'result':5}),('amplify',{'reading':4},{'total':5,'result':8}),('calibrate',{'value':8},{'total':5,'result':9}),('accumulate',{'amount':9},{'total':14,'result':14})],columns='total',stored=(14,)),
 dict(name='nested_quality',requirement='Check whether a reading is positive. Only if positive, check whether it exceeds ten. Only when both checks return true, increment the passed counter.',controlled="""State passed as integer.
Component positive.
Accept reading as integer.
Result as boolean.
Return gt(reading,0).
End.
Component sufficient.
Accept reading as integer.
Result as boolean.
Return gt(reading,10).
End.
Component increment.
Result as integer.
Update passed to add(passed,1).
Return add(passed,1).
End.""",initial={'passed':0},source={'raw':'integer'},descriptions={'fields':{'raw':'Sensor reading'},'operations':{'positive':desc('Check whether reading is positive',{'result':'Positive check'}),'sufficient':desc('Check whether reading exceeds ten',{'result':'Sufficient check'}),'increment':desc('Increment passed counter')}},rows=[{'raw':-1},{'raw':5},{'raw':12}],nodes=[node('positive',{'reading':'input.raw'}),node('sufficient',{'reading':'input.raw'},g('positive.result',True)),node('increment',{},[g('positive.result',True),g('sufficient.result',True)])],expected=[('positive',{'reading':-1},{'passed':0,'result':False}),('positive',{'reading':5},{'passed':0,'result':True}),('sufficient',{'reading':5},{'passed':0,'result':False}),('positive',{'reading':12},{'passed':0,'result':True}),('sufficient',{'reading':12},{'passed':0,'result':True}),('increment',{}, {'passed':1,'result':1})],columns='passed',stored=(1,)),
 dict(name='tariff_join',requirement='Read the priority flag. If the decision is true calculate the premium tariff, otherwise calculate the standard tariff. After either branch, accumulate exactly the returned tariff from whichever branch ran.',controlled="""State total as integer.
Component decide.
Accept priority as boolean.
Result as boolean.
Return priority.
End.
Component premium.
Result as integer.
Return 8.
End.
Component standard.
Result as integer.
Return 3.
End.
Component accumulate.
Accept tariff as integer.
Result as integer.
Update total to add(total,tariff).
Return add(total,tariff).
End.""",initial={'total':0},source={'priority':'boolean'},descriptions={'fields':{'priority':'Priority tariff flag'},'operations':{'decide':desc('Read priority flag',{'result':'Priority decision'}),'premium':desc('Calculate premium tariff',{'result':'Premium tariff'}),'standard':desc('Calculate standard tariff',{'result':'Standard tariff'}),'accumulate':desc('Accumulate selected tariff')}},rows=[{'priority':True},{'priority':False}],nodes=[node('decide',{'priority':'input.priority'}),node('premium',{},g('decide.result',True)),node('standard',{},g('decide.result',False)),node('accumulate',{'tariff':{'select':'decide.result','true':'premium.result','false':'standard.result'}})],expected=[('decide',{'priority':True},{'total':0,'result':True}),('premium',{}, {'total':0,'result':8}),('accumulate',{'tariff':8},{'total':8,'result':8}),('decide',{'priority':False},{'total':8,'result':False}),('standard',{}, {'total':8,'result':3}),('accumulate',{'tariff':3},{'total':11,'result':11})],columns='total',stored=(11,))]

def main():
    exe=Path(sys.argv[1]).resolve(strict=True);model=sys.argv[2];propose=ollama(model);passed=0
    print('CLI_SHA256',hashlib.sha256(exe.read_bytes()).hexdigest(),'MODEL',model,flush=True)
    for f in CASES:
        try:print(json.dumps(live.run(f,exe,propose)),flush=True);passed+=1
        except Exception as exc:print(json.dumps({'case':f['name'],'passed':False,'error':str(exc)}),flush=True)
    print(f'LIVE MULTILEVEL {passed}/{len(CASES)}',flush=True);return int(passed!=len(CASES))
if __name__=='__main__':raise SystemExit(main())
