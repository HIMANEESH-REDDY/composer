"""HA policy controls using the actual psycopg DSN parser and simulated sessions."""
import ast,contextlib,os,re,sys
from pathlib import Path
from unittest.mock import patch
import psycopg
from psycopg.conninfo import conninfo_to_dict
from psycopg.rows import dict_row
repo=Path(__file__).resolve().parents[1]
source=(repo/"crates/orchestration/src/relational_pg_runtime.py").read_text(encoding="utf-8")
tree=ast.parse(source)
names={"ha_config","pg_assert_primary","pg_connect","PgSession"}
nodes=[n for n in tree.body if isinstance(n,(ast.FunctionDef,ast.ClassDef)) and n.name in names]
ns={"os":os,"re":re,"psycopg":psycopg,"conninfo_to_dict":conninfo_to_dict,"dict_row":dict_row,"contextmanager":contextlib.contextmanager}
exec(compile(ast.Module(body=nodes,type_ignores=[]),"generated-pg-ha","exec"),ns)
expected="7312345678901234567"
dsn="host=127.0.0.1,127.0.0.1 port=5432,5433 dbname=app user=worker sslmode=disable"
def rejects(fn,exception=ValueError):
    try:fn()
    except exception:return
    raise AssertionError("invalid HA configuration accepted")
with patch.dict(os.environ,{},clear=True):
    assert ns["ha_config"](dsn,expected)==expected
    assert ns["ha_config"]("ignored",None) is None
    for value in ["", "0","x","1"*21]:
        rejects(lambda:ns["ha_config"](dsn,value))
    for value in ["host=127.0.0.1 dbname=app user=worker",
        "host=127.0.0.1,127.0.0.1 port=5432,5432 dbname=app user=worker",
        "host=127.0.0.1,127.0.0.1 port=5432,70000 dbname=app user=worker",
        "host=a.example,b.example dbname=app user=worker sslmode=require",
        "host=127.0.0.1,localhost user=worker",
        "host=127.0.0.1,localhost dbname=app user=worker hostaddr=127.0.0.1,127.0.0.2"]:
        rejects(lambda:ns["ha_config"](value,expected))
    assert ns["ha_config"]("host=a.example,b.example dbname=app user=worker sslmode=verify-full",expected)==expected
    os.environ["COMPOSER_2PC_SERVICE"]="alpha"
    rejects(lambda:ns["ha_config"](dsn,expected))
class Fake:
    def __init__(self,cluster=expected,recovery=False,readonly="off"):
        self.row={"cluster_id":cluster,"recovery":recovery,"read_only":readonly}
        self.closed=False;self.broken=False;self.commits=0;self.rollbacks=0
    def execute(self,sql):
        assert "pg_control_system()" in sql
        return self
    def fetchone(self):return self.row
    @contextlib.contextmanager
    def transaction(self):
        try:yield self
        except BaseException:self.rollbacks+=1;raise
        else:self.commits+=1
    def close(self):self.closed=True
with patch.dict(os.environ,{"COMPOSER_POSTGRES_DSN":dsn,"COMPOSER_POSTGRES_CLUSTER_ID":expected},clear=True):
    old=Fake();new=Fake();created=[];catalog=[]
    candidates=[old,new,Fake(cluster="1")]
    def connect(value,**kwargs):
        assert value==dsn and kwargs["target_session_attrs"]=="read-write" and kwargs["connect_timeout"]==2
        f=candidates.pop(0);created.append(f);return f
    ns["pg_catalog"]=lambda db:catalog.append(db)
    with patch.object(psycopg,"connect",connect):
        session=ns["PgSession"](ns["pg_connect"],ns["pg_assert_primary"])
        with session.transaction() as db:assert db is old
        with session.transaction() as db:assert db is old
        # Demoted primary: guard rejects before executing any operation.
        old.row["recovery"]=True
        touched=[]
        def mutation():
            with session.transaction():touched.append("mutation")
        rejects(mutation,psycopg.OperationalError)
        assert not touched and old.closed and created==[old]
        # A subsequent request chooses the next writable, verified endpoint.
        with session.transaction() as db:assert db is new
        assert catalog==[old,new]
        # Ambiguous failure is not retried; mismatched identity fails closed.
        try:
            with session.transaction():raise RuntimeError("response lost")
        except RuntimeError:pass
        assert new.closed and len(created)==2
        rejects(mutation,psycopg.OperationalError)
        assert created[-1].closed and not touched and catalog==[old,new]
    for row in [Fake(cluster="1"),Fake(recovery=True),Fake(readonly="on")]:
        rejects(lambda:ns["pg_assert_primary"](row),psycopg.OperationalError)
print("PASS: actual DSN parser, explicit HA configuration, writable-primary and cluster guards, reconnect on next request, no transaction replay (simulated connections)")
