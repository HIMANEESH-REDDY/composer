import copy,json,sys,unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from verified_dependency_graph import compile_graph,execute_graph
from infer_multilevel_graph import infer_multilevel,enumerate_multilevel
from test_verified_record_flow import route

class Multilevel(unittest.TestCase):
    def setUp(self):
        self.apis=['choose','left','right','save']
        self.catalog={'paths':{'/api/choose':route('choose',{'flag':'boolean'},{'result':'boolean'}),'/api/left':route('left',{}, {'result':'integer'}),'/api/right':route('right',{}, {'result':'integer'}),'/api/save':route('save',{'amount':'integer'},{'result':'integer'})}}
        self.plan={'source':{'flag':'boolean'},'nodes':[{'operation':'choose','arguments':{'flag':'input.flag'},'when':None},{'operation':'left','arguments':{},'when':{'ref':'choose.result','equals':True}},{'operation':'right','arguments':{},'when':{'ref':'choose.result','equals':False}},{'operation':'save','arguments':{'amount':{'select':'choose.result','true':'left.result','false':'right.result'}},'when':None}]}
        self.calls=[]
    def invoke(self,path,body):
        self.calls.append((path,body));return {'result':body['flag'] if path=='/api/choose' else 8 if path=='/api/left' else 3 if path=='/api/right' else body['amount']}
    def run_graph(self):return execute_graph(self.plan,self.catalog,self.apis,[{'flag':True},{'flag':False}],self.invoke)
    def test_join_reads_only_selected_arm(self):
        self.run_graph();self.assertEqual(self.calls,[('/api/choose',{'flag':True}),('/api/left',{}),('/api/save',{'amount':8}),('/api/choose',{'flag':False}),('/api/right',{}),('/api/save',{'amount':3})])
    def test_swapped_arms_rejected(self):
        self.plan['nodes'][-1]['arguments']['amount'].update(true='right.result',false='left.result')
        with self.assertRaises(ValueError):self.run_graph()
        self.assertEqual(self.calls,[])
    def test_missing_branch_rejected(self):
        del self.plan['nodes'][2]
        with self.assertRaises(ValueError):self.run_graph()
    def test_wrong_join_type(self):
        self.plan['nodes'][-1]['arguments']['amount']['true']='choose.result'
        with self.assertRaises(ValueError):self.run_graph()
    def test_duplicate_guard_rejected(self):
        self.plan['nodes'][1]['when']=[{'ref':'choose.result','equals':True},{'ref':'choose.result','equals':False}]
        with self.assertRaises(ValueError):self.run_graph()
    def test_nested_short_circuit(self):
        self.apis=['choose','inspect','save'];self.catalog['paths']['/api/inspect']=route('inspect',{}, {'result':'boolean','amount':'integer'})
        self.plan['nodes']=[self.plan['nodes'][0],{'operation':'inspect','arguments':{},'when':{'ref':'choose.result','equals':True}},{'operation':'save','arguments':{'amount':'inspect.amount'},'when':[{'ref':'choose.result','equals':True},{'ref':'inspect.result','equals':True}]}]
        calls=[]
        def invoke(p,b):
            calls.append(p);return {'result':b['flag']} if p=='/api/choose' else {'result':True,'amount':9} if p=='/api/inspect' else {'result':b['amount']}
        execute_graph(self.plan,self.catalog,self.apis,[{'flag':False},{'flag':True}],invoke);self.assertEqual(calls,['/api/choose','/api/choose','/api/inspect','/api/save'])
        self.plan['nodes'][2]['when'].reverse()
        with self.assertRaises(ValueError):compile_graph(self.plan,self.catalog,self.apis)
    def test_advisory_join_inference(self):
        desc={'fields':{'flag':'Selection flag'},'operations':{'choose':{'description':'Choose branch','outputs':{'result':'Decision'}},'left':{'description':'Left value','outputs':{'result':'Left amount'}},'right':{'description':'Right value','outputs':{'result':'Right amount'}},'save':{'description':'Save amount','outputs':{}}}}
        self.assertIn(self.plan,enumerate_multilevel(self.plan['source'],self.catalog,desc))
        def select(s,p,f):
            c=next(c for c in p['candidates'] if c['steps']==['choose(flag=input.flag)','if choose.result=true: left()','if choose.result=false: right()','save(amount=select(choose.result, left.result, right.result))'])
            return json.dumps({'candidate_id':c['id']})
        result=infer_multilevel('Choose then save chosen branch value.',self.plan['source'],self.catalog,desc,select);self.assertEqual(result['plan'],self.plan);self.assertFalse(result['execution_authorized'])
        with self.assertRaises(ValueError):infer_multilevel('Choose',self.plan['source'],self.catalog,desc,lambda *a:'{"candidate_id":"invalid"}')
        with self.assertRaises(RuntimeError):infer_multilevel('Choose',self.plan['source'],self.catalog,desc,lambda *a:'{"candidate_id":null}')
if __name__=='__main__':unittest.main()
