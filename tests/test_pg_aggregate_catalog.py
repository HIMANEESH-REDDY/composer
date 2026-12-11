"""Catalog admission controls for experimental aggregate triggers (mock DB)."""
import ast
import copy
import os
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT=Path(__file__).resolve().parents[1]
source=ast.parse((ROOT/"crates/orchestration/src/relational_pg_runtime.py").read_text(encoding="utf-8"))
fn=next(n for n in source.body if isinstance(n,ast.FunctionDef) and n.name=="pg_business_catalog")
config={"pg_business":{"lock_writer":"lock body","check_rules":"check body"},"schema":{"tables":{"parents":{},"children":{}}}}
namespace={"CONFIG":config,"os":os}
exec(compile(ast.Module(body=[fn],type_ignores=[]),"pg_business_catalog","exec"),namespace)
admit=namespace["pg_business_catalog"]

class Rows:
    def __init__(self,values):self.values=values
    def fetchall(self):return self.values
    def fetchone(self):return self.values

class Database:
    def __init__(self):
        self.functions=[{"proname":name,"prosrc":body,"prosecdef":True,"provolatile":"v","proconfig":["search_path=pg_catalog"],"pronargs":0,"trigger_result":True,"owns_function":False} for name,body in config["pg_business"].items()]
        self.guard={"owns_guard":False,"schema_access":False,"guard_access":False}
        self.triggers=[{"relname":table,"tgname":name,"tgtype":kind,"tgenabled":"A","unconditional":True,"function_schema":"composer_business","proname":func,"tgnargs":0,"elevated_dml":False}
                       for table in config["schema"]["tables"] for name,kind,func in [("composer_business_lock",62,"lock_writer"),("composer_business_check",60,"check_rules")]]
    def execute(self,query):
        if "FROM pg_proc" in query:return Rows(self.functions)
        if "FROM pg_class c" in query:return Rows(self.guard)
        if "FROM pg_trigger" in query:return Rows(self.triggers)
        raise AssertionError(query)

class Catalog(unittest.TestCase):
    def test_expected(self):
        with patch.dict(os.environ,{},clear=True):admit(Database())
    def test_function_body_drift(self):
        db=Database();db.functions[0]["prosrc"]="weakened"
        with patch.dict(os.environ,{},clear=True),self.assertRaisesRegex(ValueError,"function drift"):admit(db)
    def test_security_drift(self):
        db=Database();db.functions[0]["proconfig"]=["search_path=public"]
        with patch.dict(os.environ,{},clear=True),self.assertRaisesRegex(ValueError,"security drift"):admit(db)
    def test_guard_access(self):
        db=Database();db.guard["guard_access"]=True
        with patch.dict(os.environ,{},clear=True),self.assertRaisesRegex(ValueError,"privilege drift"):admit(db)
    def test_disabled_trigger(self):
        db=Database();db.triggers[0]["tgenabled"]="D"
        with patch.dict(os.environ,{},clear=True),self.assertRaisesRegex(ValueError,"trigger drift"):admit(db)
    def test_unsupported_2pc(self):
        with patch.dict(os.environ,{"COMPOSER_2PC_SERVICE":"sample"},clear=True),self.assertRaisesRegex(ValueError,"excludes 2PC"):admit(Database())

if __name__=="__main__":unittest.main()
