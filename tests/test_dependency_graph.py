import copy,json,sys,unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from verified_dependency_graph import compile_graph,execute_graph
from infer_dependency_graph import infer_graph,enumerate_graphs
from test_verified_record_flow import route

class Graph(unittest.TestCase):
    def setUp(self):
        self.apis=['check','accept_item','reject_item','audit']
        self.cat={'paths':{'/api/check':route('check',{'amount':'integer'},{'result':'boolean','value':'integer'}),'/api/accept_item':route('accept_item',{'amount':'integer'},{'result':'integer'}),'/api/reject_item':route('reject_item',{}, {'result':'integer'}),'/api/audit':route('audit',{'amount':'integer'},{'result':'integer'})}}
        self.plan={'source':{'amount':'integer'},'nodes':[{'operation':'check','arguments':{'amount':'input.amount'},'when':None},{'operation':'accept_item','arguments':{'amount':'check.value'},'when':{'ref':'check.result','equals':True}},{'operation':'reject_item','arguments':{},'when':{'ref':'check.result','equals':False}}]}
        self.calls=[]
    def invoke(self,path,body):
        self.calls.append((path,body))
        if path=='/api/check':return {'result':body['amount']>0,'value':body['amount']*2}
        return {'result':body.get('amount',0)}
    def run_graph(self,rows=None):return execute_graph(self.plan,self.cat,self.apis,rows or [{'amount':3},{'amount':-1}],self.invoke)
    def test_branch_and_output_dependency(self):
        proof=self.run_graph();self.assertEqual(self.calls,[('/api/check',{'amount':3}),('/api/accept_item',{'amount':6}),('/api/check',{'amount':-1}),('/api/reject_item',{})]);self.assertEqual([x['status'] for x in proof['trace']],['called','called','skipped','called','skipped','called']);self.assertFalse(proof['independently_verified'])
    def test_forward_reference(self):
        self.plan['nodes'].reverse()
        with self.assertRaises(ValueError):self.run_graph()
        self.assertFalse(self.calls)
    def test_type_mismatch(self):
        self.plan['nodes'][1]['arguments']['amount']='check.result'
        with self.assertRaises(ValueError):self.run_graph()
    def test_unconditional_read_of_optional_output(self):
        self.plan['nodes'].append({'operation':'audit','arguments':{'amount':'accept_item.result'},'when':None})
        with self.assertRaises(ValueError):self.run_graph()
    def test_same_guard_dependency(self):
        self.plan['nodes'].append({'operation':'audit','arguments':{'amount':'accept_item.result'},'when':{'ref':'check.result','equals':True}})
        self.run_graph();self.assertIn(('/api/audit',{'amount':6}),self.calls)
    def test_wrong_guard_dependency(self):
        self.plan['nodes'].append({'operation':'audit','arguments':{'amount':'accept_item.result'},'when':{'ref':'check.result','equals':False}})
        with self.assertRaises(ValueError):self.run_graph()
    def test_bad_late_input(self):
        with self.assertRaises(ValueError):self.run_graph([{'amount':1},{'amount':True}])
        self.assertFalse(self.calls)
    def test_duplicate_and_unapproved(self):
        self.plan['nodes'].append(copy.deepcopy(self.plan['nodes'][0]))
        with self.assertRaises(ValueError):self.run_graph()
        self.plan['nodes'].pop();self.apis.remove('reject_item')
        with self.assertRaises(ValueError):self.run_graph()
    def test_bad_response_stops(self):
        calls=[]
        def bad(p,v):calls.append(p);return {'result':1,'value':0}
        with self.assertRaises(ValueError):execute_graph(self.plan,self.cat,self.apis,[{'amount':1}],bad)
        self.assertEqual(calls,['/api/check'])
    def test_infer_catalog_selection(self):
        d={'fields':{'amount':'Item amount'},'operations':{'check':{'description':'Check amount','outputs':{'result':'Approved','value':'Processed amount'}},'accept_item':{'description':'Accept processed amount','outputs':{}},'reject_item':{'description':'Reject','outputs':{}}}}
        candidates=enumerate_graphs(self.plan['source'],self.cat,d);self.assertIn(self.plan,candidates)
        def propose(s,p,f):
            c=next(c for c in p['candidates'] if c['steps']==['check(amount=input.amount)','if check.result == true: accept_item(amount=check.value)','if check.result == false: reject_item()'])
            return json.dumps({'candidate_id':c['id']})
        result=infer_graph('Check then accept processed amount if approved else reject.',self.plan['source'],self.cat,d,propose);self.assertEqual(result['plan'],self.plan);self.assertFalse(result['execution_authorized'])
        with self.assertRaises(ValueError):infer_graph('Check',self.plan['source'],self.cat,d,lambda *a:'{"candidate_id":"bad"}')
        with self.assertRaises(RuntimeError):infer_graph('Check',self.plan['source'],self.cat,d,lambda *a:'{"candidate_id":null}')
if __name__=='__main__':unittest.main()
