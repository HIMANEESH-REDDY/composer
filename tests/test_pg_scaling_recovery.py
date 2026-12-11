"""Control tests: real journal persistence, simulated PG connections/replicas."""
import ast,contextlib,importlib.util,sys,tempfile,threading
from pathlib import Path
repo=Path(__file__).resolve().parents[1]
def load(name,path):
    spec=importlib.util.spec_from_file_location(name,path)
    m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
poolmod=load("pool",repo/"crates/orchestration/src/pg_replica_pool.py")
coord=load("coord",repo/"scripts/coordinate_postgres_http.py")
# Test exactly the compiler-embedded session class with a deterministic driver.
tree=ast.parse((repo/"crates/orchestration/src/relational_pg_runtime.py").read_text(encoding="utf-8"))
node=next(n for n in tree.body if isinstance(n,ast.ClassDef) and n.name=="PgSession")
ns={"contextmanager":contextlib.contextmanager}
exec(compile(ast.Module(body=[node],type_ignores=[]),"pg-session","exec"),ns)
class Connection:
    closed=False;broken=False
    def __init__(self):self.commits=0;self.rollbacks=0
    @contextlib.contextmanager
    def transaction(self):
        try:yield self
        except BaseException:self.rollbacks+=1;raise
        else:self.commits+=1
    def close(self):self.closed=True
connections=[]
def connect():
    c=Connection();connections.append(c);return c
session=ns["PgSession"](connect)
for i in range(5):
    with session.transaction() as c:assert c is connections[0]
assert len(connections)==1 and connections[0].commits==5
try:
    with session.transaction():raise ValueError("failed mutation")
except ValueError:pass
else:raise AssertionError("failure swallowed")
assert connections[0].closed and connections[0].rollbacks==1
with session.transaction() as c:assert c is connections[1]
session.close();assert c.closed
# Policy and lifecycle controls. Actual HTTP routing has separate tests.
class Replica:
    def __init__(self,index):
        self.index=index;self.port=10000+index;self.lock=threading.Lock();self.retiring=False
    def healthy(self):return True
p=poolmod.Pool([Replica(0)],["/api/items/create"])
removed=[]
sc=poolmod.ScaleController(p,1,3,Replica,lambda r:removed.append(r.index))
for _ in range(2):p.saturated+=2;sc.tick()
assert len(p.replicas)==2 and sc.events[-1]=="scaled_up"
for _ in range(2):p.saturated+=2;sc.tick()
assert len(p.replicas)==3
for _ in range(4):p.saturated+=2;sc.tick()
assert len(p.replicas)==3
victim=p.replicas[-1]
with victim.lock:
    for _ in range(8):sc.tick()
    assert len(p.replicas)==3
for _ in range(6):sc.tick()
assert victim.retiring and removed==[victim.index] and len(p.replicas)==2
for _ in range(6):sc.tick()
assert len(p.replicas)==1
# Real durable local SQLite coordinator journal, simulated remote states.
intent={"participants":[{"service":s,"batch":[{"path":"/api/items/create","request":{"id":1}}]} for s in ("alpha","beta")]}
endpoints={"alpha":{"port":11001,"token":"a"*64},"beta":{"port":11002,"token":"b"*64}}
states={};events=[]
def request(endpoint,action,body):
    key=(body["service"],body["transaction"],body["digest"])
    events.append(action)
    old=states.get(key,"absent")
    if action=="prepare":assert old=="absent";states[key]="prepared"
    elif action=="commit":assert old in ("prepared","committed");states[key]="committed"
    elif action=="abort":assert old!="committed";states[key]="absent"
    return states.get(key,"absent")
coord.request=request
def interrupted(phase,index):
    if phase=="commit" and index==0:raise KeyboardInterrupt()
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp);journal=root/"commit.sqlite"
    try:coord.execute(intent,endpoints,journal,interrupt=interrupted)
    except KeyboardInterrupt:pass
    else:raise AssertionError("crash not injected")
    events.clear()
    assert coord.recover(journal,endpoints)["outcome"]=="committed"
    assert events==["commit","commit"]
    events.clear()
    assert coord.recover(journal,endpoints)["outcome"]=="committed"
    assert events==["commit","commit"]
    journal=root/"undecided.sqlite"
    def crash(phase,index):
        if phase=="prepare" and index==0:raise KeyboardInterrupt()
    try:coord.execute(intent,endpoints,journal,interrupt=crash)
    except KeyboardInterrupt:pass
    else:raise AssertionError("crash not injected")
    events.clear()
    assert coord.recover(journal,endpoints)["outcome"]=="aborted"
    assert events==["abort","abort"]
    missing=root/"missing.sqlite"
    try:coord.recover(missing,endpoints)
    except ValueError:pass
    else:raise AssertionError("missing journal accepted")
    assert not missing.exists()
print("PASS: connection reuse/discard controls, bounded scale/drain, durable journal commit/abort recovery (simulated participants)")
