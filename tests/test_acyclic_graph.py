import json,sys,unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from infer_acyclic_graph import enumerate_acyclic,infer_acyclic
from test_verified_record_flow import route
from verified_dependency_graph import execute_graph

class Acyclic(unittest.TestCase):
    def setUp(self):
        # Four-node untemplated graph: independent typed branches, one of
        # which has a second stage, converging at a common consumer.
        self.source={'reading':'integer','flag':'boolean'}
        definitions={'scale':({'value':'integer'},{'result':'integer'}),'offset':({'value':'integer'},{'result':'string'}),'permit':({'flag':'boolean'},{'result':'boolean'}),'store':({'label':'string','allowed':'boolean'},{'result':'boolean'})}
        self.cat={'paths':{'/api/'+k:route(k,*v) for k,v in definitions.items()}}
        self.desc={'fields':{'reading':'Raw reading','flag':'Flag'},'operations':{k:{'description':k,'outputs':{'result':k+' result'} if k!='store' else {}} for k in definitions}}
        def n(op,args):return {'operation':op,'arguments':args,'when':None}
        self.nodes=[n('scale',{'value':'input.reading'}),n('offset',{'value':'scale.result'}),n('permit',{'flag':'input.flag'}),n('store',{'label':'offset.result','allowed':'permit.result'})]
    def test_generic_four_node_fanin(self):
        self.assertIn({'source':self.source,'nodes':self.nodes},enumerate_acyclic(self.source,self.cat,self.desc))
        def propose(s,p,f):
            c=next(c for c in p['candidates'] if c['steps']==['scale(value=input.reading)','offset(value=scale.result)','permit(flag=input.flag)','store(allowed=permit.result, label=offset.result)'])
            return json.dumps({'candidate_id':c['id']})
        draft=infer_acyclic('Scale then offset and independently check permission, then store both results.',self.source,self.cat,self.desc,propose)
        self.assertEqual(draft['plan']['nodes'],self.nodes);self.assertFalse(draft['execution_authorized'])
        calls=[]
        def invoke(p,b):
            calls.append((p,b));return {'result':b['value']*2 if p=='/api/scale' else str(b['value']+1) if p=='/api/offset' else not b['flag'] if p=='/api/permit' else b['allowed']}
        execute_graph(draft['plan'],self.cat,list(self.desc['operations']),[{'reading':3,'flag':False}],invoke)
        self.assertEqual(calls[-1],('/api/store',{'label':'7','allowed':True}))
    def test_no_disconnected_nodes(self):
        for p in enumerate_acyclic(self.source,self.cat,self.desc):
            used={n['operation'] for n in p['nodes'][:-1]}
            refs={v.split('.')[0] for n in p['nodes'] for v in n['arguments'].values()}
            self.assertTrue(used<=refs)
    def test_unknown_candidate(self):
        with self.assertRaises(ValueError):infer_acyclic('Store',self.source,self.cat,self.desc,lambda *a:'{"candidate_id":"invalid"}')
if __name__=='__main__':unittest.main()
