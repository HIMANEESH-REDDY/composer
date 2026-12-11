"""Real loopback HTTP control test. The backends are fixtures, not PostgreSQL."""
import contextlib,importlib.util,json,sys,threading,time,urllib.request,urllib.error
from pathlib import Path
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from concurrent.futures import ThreadPoolExecutor
spec=importlib.util.spec_from_file_location("pool",Path(__file__).resolve().parents[1]/"crates/orchestration/src/pg_replica_pool.py")
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
token="x"*48;records=[];lock=threading.Lock();overlap=threading.Event();active=0;peak=0
def backend(index):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*a):pass
        def reply(self,code,obj):
            raw=json.dumps(obj).encode();self.send_response(code);self.send_header("Content-Length",str(len(raw)));self.end_headers();self.wfile.write(raw)
        def do_GET(self):
            self.reply(200,{"status":"ok","database":"ok"})
        def do_POST(self):
            global active,peak
            value=json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            with lock:
                active+=1;peak=max(peak,active);records.append((index,value["id"]))
                if active>=2:overlap.set()
            try:
                if value.get("parallel"):overlap.wait(3)
                if value.get("lose"):
                    self.close_connection=True
                    return
                self.reply(200,value)
            finally:
                with lock:active-=1
    return ThreadingHTTPServer(("127.0.0.1",0),Handler)
def serve(stack,server):
    stack.enter_context(server)
    t=threading.Thread(target=server.serve_forever,daemon=True);t.start()
    stack.callback(lambda:(server.shutdown(),t.join(5)))
    return server
with contextlib.ExitStack() as stack:
    backends=[serve(stack,backend(i)) for i in range(2)]
    pool=m.Pool([m.Replica(i,s.server_port) for i,s in enumerate(backends)],["/api/items/create"])
    gateway=serve(stack,m.server_for(pool,token))
    origin=f"http://127.0.0.1:{gateway.server_port}"
    def call(path,obj=None,auth=True):
        headers={"Content-Type":"application/json"}
        if auth:headers["Authorization"]="Bearer "+token
        req=urllib.request.Request(origin+path,data=json.dumps(obj).encode() if obj is not None else None,headers=headers)
        opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
        try:r=opener.open(req,timeout=25)
        except urllib.error.HTTPError as e:r=e
        with r:return r.status,json.loads(r.read())
    assert call("/api/items/create",{"id":0},False)[0]==401 and not records
    assert call("/api/transaction/commit",{"id":0})[0]==404 and not records
    with ThreadPoolExecutor(max_workers=2) as ex:
        futures=[ex.submit(call,"/api/items/create",{"id":i,"parallel":True}) for i in (1,2)]
        assert all(f.result()[0]==200 for f in futures)
    assert peak==2 and {i for i,_ in records}=={0,1}
    assert call("/api/items/create",{"id":3,"lose":True})[0]==503
    assert sum(n==3 for _,n in records)==1
    backends[0].shutdown();backends[0].server_close()
    for i in range(4,8):assert call("/api/items/create",{"id":i})[0]==200
    assert all(index==1 for index,n in records if n>=4)
    assert call("/health")[1]["healthy"]==1
    assert sorted(n for _,n in records)==list(range(1,8))
print(json.dumps({"http_parallel_peak":peak,"balanced":True,"unhealthy_replica_skipped":True,"no_retry_after_lost_response":True,"authorization":True,"database_verified":False}))
