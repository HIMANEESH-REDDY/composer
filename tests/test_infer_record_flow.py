"""Advisory inference regressions: structural validity is not semantic proof."""
import copy
import json
import sys
import unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from infer_record_flow import infer_flow,candidate_catalog,workflow_catalog
from test_verified_record_flow import route

class Inference(unittest.TestCase):
    def setUp(self):
        self.source={'weight':'integer','fee':'integer'}
        self.catalog={'paths':{'/api/log_weight':route('log_weight',{'amount':'integer'},{'result':'integer'}),'/api/log_fee':route('log_fee',{'amount':'integer'},{'result':'integer'}),'/api/ignore':route('ignore',{'flag':'boolean'},{'result':'boolean'})}}
        self.desc={'fields':{'weight':'Mass in grams','fee':'Shipping fee in cents'},'operations':{'log_weight':'Accumulate mass in grams','log_fee':'Accumulate shipping fee in cents','ignore':'Set a flag'}}
        self.request='Record mass before shipping fee.'
    def run_infer(self,propose):
        return infer_flow(self.request,self.source,self.catalog,self.desc,propose)
    def correct(self,system,payload,schema):
        self.assertEqual(set(payload),{'requirement','source','field_descriptions','operation_descriptions','candidates','feedback'})
        self.assertEqual(len(payload['candidates']),4)
        expected=[{'operation':'log_weight','arguments':{'amount':'weight'}},{'operation':'log_fee','arguments':{'amount':'fee'}}]
        self.assertEqual(schema['properties']['candidate_id']['enum'],['w0','w1','w2','w3',None])
        chosen=next(c['id'] for c in payload['candidates'] if c['steps']==['log_weight(amount=weight)','log_fee(amount=fee)'])
        return json.dumps({'candidate_id':chosen})
    def test_mapping_and_order(self):
        result=self.run_infer(self.correct)
        self.assertEqual(result['plan']['operations'],[{'operation':'log_weight','arguments':{'amount':'weight'}},{'operation':'log_fee','arguments':{'amount':'fee'}}])
        self.assertFalse(result['execution_authorized']);self.assertFalse(result['independently_verified'])
    def test_retry_invalid_id(self):
        calls=[]
        def propose(s,p,f):
            calls.append(p['feedback'])
            return '{"candidate_id":"unknown"}' if len(calls)==1 else self.correct(s,p,f)
        self.run_infer(propose);self.assertIsNone(calls[0]);self.assertIsNotNone(calls[1])
    def test_complete_candidates_are_distinct_and_cover_inputs(self):
        for c in workflow_catalog(self.source,candidate_catalog(self.source,self.catalog,self.desc)):
            self.assertEqual(len({s['operation'] for s in c['steps']}),len(c['steps']))
            self.assertEqual({v for s in c['steps'] for v in s['arguments'].values()},set(self.source))
    def test_reject_invented_selection(self):
        with self.assertRaises(ValueError):self.run_infer(lambda *a:'{"candidate_id":"w99"}')
    def test_reject_extra_authority(self):
        with self.assertRaises(ValueError):self.run_infer(lambda *a:'{"candidate_id":"w0","execute":true}')
    def test_uncertainty_fails_closed(self):
        with self.assertRaises(RuntimeError):self.run_infer(lambda *a:'{"candidate_id":null}')
    def test_duplicate_json_key(self):
        with self.assertRaises(ValueError):self.run_infer(lambda *a:'{"candidate_id":null,"candidate_id":"w0"}')
    def test_only_approved_catalog(self):
        self.desc['operations']['invented']='Not reviewed'
        with self.assertRaises(ValueError):self.run_infer(self.correct)
    def test_candidate_budget(self):
        source={f'field_{i}':'integer' for i in range(5)}
        cat={'paths':{'/api/log':route('log',{'a':'integer','b':'integer'},{'result':'integer'})}}
        desc={'fields':{k:k for k in source},'operations':{'log':'Log data'}}
        with self.assertRaises(ValueError):candidate_catalog(source,cat,desc)
    def test_same_type_semantics_not_proven(self):
        def wrong(s,p,f):
            candidate=next(c for c in p['candidates'] if c['steps'][0]=='log_weight(amount=fee)')
            return json.dumps({'candidate_id':candidate['id']})
        result=self.run_infer(wrong)
        self.assertEqual(result['plan']['operations'][0]['arguments'],{'amount':'fee'})
        self.assertFalse(result['independently_verified'])
    def test_workflow_budget(self):
        source={'x':'integer'};edges=[{'operation':f'op_{i}','arguments':{'value':'x'}} for i in range(5)]
        with self.assertRaises(ValueError):workflow_catalog(source,edges)
if __name__=='__main__':unittest.main()
