"""Independent regression checks for the reviewed record flow boundary."""
import copy
import sys
import unittest
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from verified_record_flow import execute_flow, MAX_INT


def schema(fields):
    return {"type":"object", "properties":{k:({"type":v,"minimum":-MAX_INT,"maximum":MAX_INT} if v=="integer" else {"type":v}) for k,v in fields.items()}, "required":list(fields),"additionalProperties":False}


def route(name, request, response):
    return {"post":{"operationId":name,"requestBody":{"required":True,"content":{"application/json":{"schema":schema(request)}}},"responses":{"200":{"content":{"application/json":{"schema":schema(response)}}}}}}


class Flow(unittest.TestCase):
    def setUp(self):
        self.plan={"source":{"raw":"integer","flag":"boolean"},"adapted":{"amount":"integer","enabled":"boolean"},"operations":[{"operation":"add_count","arguments":{"value":"amount"}},{"operation":"set_flag","arguments":{"active":"enabled"}}]}
        self.catalog={"paths":{"/api/add_count":route("add_count",{"value":"integer"},{"result":"integer"}),"/api/set_flag":route("set_flag",{"active":"boolean"},{"result":"boolean"})}}
        self.calls=[]
    def adapt(self,v):return {"amount":v["raw"],"enabled":v["flag"]}
    def invoke(self,p,v):
        self.calls.append((p,v))
        return {"result":next(iter(v.values()))}
    def run_flow(self, records=None, adapt=None, invoke=None):
        return execute_flow(self.plan,self.catalog,records if records is not None else [{"raw":7,"flag":True},{"raw":-2,"flag":False}],adapt or self.adapt,invoke or self.invoke)
    def test_order_and_generic_mapping(self):
        result=self.run_flow()
        self.assertEqual(self.calls,[("/api/add_count",{"value":7}),("/api/set_flag",{"active":True}),("/api/add_count",{"value":-2}),("/api/set_flag",{"active":False})])
        self.assertEqual([x["response"]["result"] for x in result["trace"]],[7,True,-2,False])
        self.assertFalse(result["independently_verified"])
    def test_wrong_mapping_rejected_before_mutation(self):
        self.plan["operations"][0]["arguments"]["value"]="enabled"
        with self.assertRaises(ValueError):self.run_flow()
        self.assertEqual(self.calls,[])
    def test_unknown_operation_rejected(self):
        self.plan["operations"][0]["operation"]="unreviewed"
        with self.assertRaises(ValueError):self.run_flow()
        self.assertEqual(self.calls,[])
    def test_late_input_rejected_before_mutation(self):
        with self.assertRaises(ValueError):self.run_flow([{"raw":7,"flag":True},{"raw":True,"flag":False}])
        self.assertEqual(self.calls,[])
    def test_late_adapter_error_rejected_before_mutation(self):
        def adapt(v):return self.adapt(v) if v["raw"]>0 else {"amount":False,"enabled":True}
        with self.assertRaises(ValueError):self.run_flow(adapt=adapt)
        self.assertEqual(self.calls,[])
    def test_unused_fields_and_duplicate_operations(self):
        self.plan["operations"].append(copy.deepcopy(self.plan["operations"][0]))
        with self.assertRaises(ValueError):self.run_flow()
        self.plan["operations"]=self.plan["operations"][:1]
        with self.assertRaises(ValueError):self.run_flow()
        self.assertEqual(self.calls,[])
    def test_failed_response_stops_without_retry(self):
        def fail(path,request):self.calls.append((path,request));return {"result":"wrong"}
        with self.assertRaises(ValueError):self.run_flow(invoke=fail)
        self.assertEqual(len(self.calls),1)
    def test_unclosed_or_unbounded_catalog_rejected(self):
        spec=self.catalog["paths"]["/api/add_count"]["post"]["requestBody"]["content"]["application/json"]["schema"]
        spec["additionalProperties"]=True
        with self.assertRaises(ValueError):self.run_flow()
        spec["additionalProperties"]=False
        spec["properties"]["value"]["maximum"]=MAX_INT+1
        with self.assertRaises(ValueError):self.run_flow()
        self.assertEqual(self.calls,[])

if __name__=="__main__":unittest.main()
