"""Bounded private replica pool for compiler-generated PostgreSQL services.
Each replica uses the same caller-provisioned database. No write retries."""
import argparse,contextlib,hmac,json,os,queue,re,subprocess,sys,threading,time
import urllib.request,urllib.error
from pathlib import Path
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer

LIMIT=65536
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs):return None
def unique(items):
    out={}
    for k,v in items:
        if k in out:raise ValueError("duplicate field")
        out[k]=v
    return out
def decode(raw):
    return json.loads(raw,object_pairs_hook=unique,parse_constant=lambda _: (_ for _ in ()).throw(ValueError("invalid number")))
def exchange(port,path,body=None):
    if not 1<=port<=65535:raise ValueError("invalid port")
    req=urllib.request.Request("http://127.0.0.1:"+str(port)+path,data=body,
        headers={"Content-Type":"application/json"} if body is not None else {})
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    try:res=opener.open(req,timeout=12 if body is not None else 6)
    except urllib.error.HTTPError as e:res=e
    with res:
        raw=res.read(1048577)
        if len(raw)>1048576:raise ValueError("response too large")
        result=decode(raw)
        return res.status,result
class Replica:
    def __init__(self,index,port,process=None):
        self.index=index;self.port=port;self.process=process;self.lock=threading.Lock();self.retiring=False
    def healthy(self):
        if self.process is not None and self.process.poll() is not None:return False
        try:return exchange(self.port,"/health")== (200,{"status":"ok","database":"ok"})
        except Exception:return False
class Pool:
    def __init__(self,replicas,routes):
        if not 1<=len(replicas)<=4 or len({r.port for r in replicas})!=len(replicas):raise ValueError("1-4 distinct replicas required")
        self.replicas=replicas;self.routes=frozenset(routes);self.cursor=0;self.lock=threading.Lock()
        self.counts={r.index:0 for r in replicas}
        self.saturated=0;self.unavailable=0;self.completed=0
    def dispatch(self,path,body):
        if path not in self.routes:return 404,{"error":"unknown route"}
        with self.lock:
            order=self.replicas[self.cursor:]+self.replicas[:self.cursor]
            self.cursor=(self.cursor+1)%len(self.replicas)
        busy=0;unhealthy=0
        for replica in order:
            if not replica.lock.acquire(blocking=False):busy+=1;continue
            try:
                if replica.retiring or not replica.healthy():unhealthy+=1;continue
                with self.lock:self.counts[replica.index]+=1
                try:
                    # Once dispatched, never send the request to another replica.
                    result=exchange(replica.port,path,body)
                    with self.lock:self.completed+=1
                    return result
                except Exception:
                    return 503,{"error":"replica response unavailable; outcome may be committed"}
            finally:replica.lock.release()
        with self.lock:
            if busy==len(order):self.saturated+=1
            else:self.unavailable+=1
        return 503,{"error":"no healthy idle replica"}
    def health(self):
        healthy=0;busy=0
        with self.lock:replicas=list(self.replicas)
        for r in replicas:
            if not r.lock.acquire(blocking=False):
                busy+=1;continue
            try:healthy+=int(not r.retiring and r.healthy())
            finally:r.lock.release()
        return {"healthy":healthy,"busy":busy,"replicas":len(replicas)}
class ScaleController:
    """Explicit opt-in, bounded lifecycle; no changes to the shared database."""
    def __init__(self,pool,minimum,maximum,factory,dispose,interval=5):
        if not 1<=minimum<=len(pool.replicas)<=maximum<=4:raise ValueError("invalid scaling envelope")
        self.pool=pool;self.minimum=minimum;self.maximum=maximum
        self.factory=factory;self.dispose=dispose;self.interval=interval
        self.next_id=max(r.index for r in pool.replicas)+1
        self.last_pressure=0;self.last_completed=0;self.pressure_windows=0;self.idle_windows=0
        self.attempts=0;self.events=[];self.stopped=threading.Event()
    def record(self,event):
        self.events.append(event);self.events=self.events[-32:]
    def tick(self):
        p=self.pool
        with p.lock:
            pressure=p.saturated-self.last_pressure;self.last_pressure=p.saturated
            activity=p.completed-self.last_completed;self.last_completed=p.completed
            count=len(p.replicas)
        state=p.health()
        self.pressure_windows=self.pressure_windows+1 if pressure>=2 and state["healthy"]+state["busy"]==count else 0
        self.idle_windows=self.idle_windows+1 if activity==0 and pressure==0 and state["healthy"]==count else 0
        if self.pressure_windows>=2 and count<self.maximum and self.attempts<8:
            self.pressure_windows=0;self.attempts+=1
            try:r=self.factory(self.next_id)
            except Exception:self.record("scale_up_failed");return
            self.next_id+=1
            with p.lock:p.replicas.append(r);p.counts[r.index]=0
            self.record("scaled_up")
        elif self.idle_windows>=6 and count>self.minimum:
            self.idle_windows=0
            with p.lock:
                r=p.replicas[-1]
                if not r.lock.acquire(blocking=False):return
                r.retiring=True
                p.replicas.remove(r);p.cursor%=len(p.replicas)
            try:self.dispose(r);self.record("scaled_down")
            finally:r.lock.release()
    def run(self):
        while not self.stopped.wait(self.interval):
            try:self.tick()
            except Exception:self.record("controller_error")

class BoundedServer(ThreadingHTTPServer):
    daemon_threads=False
    block_on_close=True
    def __init__(self,address,handler,capacity):
        self.slots=threading.BoundedSemaphore(capacity)
        super().__init__(address,handler)
    def process_request(self,request,address):
        if not self.slots.acquire(blocking=False):
            self.shutdown_request(request);return
        try:super().process_request(request,address)
        except BaseException:self.slots.release();raise
    def process_request_thread(self,request,address):
        try:super().process_request_thread(request,address)
        finally:self.slots.release()
def server_for(pool,token,port=0):
    if not isinstance(token,str) or not re.fullmatch(r"[A-Za-z0-9_-]{32,128}",token):raise ValueError("invalid pool token")
    class Handler(BaseHTTPRequestHandler):
        def setup(self):
            super().setup();self.connection.settimeout(5)
        def log_message(self,*args):pass
        def reply(self,status,obj):
            raw=json.dumps(obj,ensure_ascii=True,separators=(",",":"),allow_nan=False).encode()
            self.send_response(status);self.send_header("Content-Type","application/json")
            self.send_header("Cache-Control","no-store");self.send_header("Content-Length",str(len(raw)))
            self.end_headers();self.wfile.write(raw)
        def authorized(self):
            values=self.headers.get_all("Authorization") or []
            return len(values)==1 and hmac.compare_digest(values[0].encode(),("Bearer "+token).encode())
        def do_GET(self):
            if not self.authorized():return self.reply(401,{"error":"unauthorized"})
            if self.path!="/health":return self.reply(404,{"error":"unknown route"})
            info=pool.health()
            with pool.lock:
                info["dispatches"]=dict(pool.counts)
                info["saturated"]=pool.saturated;info["unavailable"]=pool.unavailable
                info["completed"]=pool.completed
            controller=getattr(pool,"controller",None)
            if controller is not None:info["scaling"]={"minimum":controller.minimum,"maximum":controller.maximum,"events":list(controller.events)}
            return self.reply(200 if info["healthy"] else 503,info)
        def do_POST(self):
            self.close_connection=True
            try:
                lengths=self.headers.get_all("Content-Length") or []
                if self.headers.get("Transfer-Encoding") or len(lengths)!=1 or not 0<int(lengths[0])<=LIMIT:raise ValueError("invalid body")
                raw=self.rfile.read(int(lengths[0]))
                if len(raw)!=int(lengths[0]):raise ValueError("incomplete body")
            except (ValueError,OSError):return self.reply(400,{"error":"invalid body"})
            if not self.authorized():return self.reply(401,{"error":"unauthorized"})
            if self.headers.get_content_type()!="application/json":return self.reply(415,{"error":"expected JSON"})
            try:decode(raw)
            except (ValueError,UnicodeError):return self.reply(400,{"error":"invalid JSON"})
            status,result=pool.dispatch(self.path,raw)
            return self.reply(status,result)
    return BoundedServer(("127.0.0.1",port),Handler,8)
def stop(process):
    if process.poll() is None:
        process.terminate()
        try:process.wait(timeout=10)
        except subprocess.TimeoutExpired:process.kill();process.wait(timeout=10)
    if not process.stdout.closed:process.stdout.close()
def launch(root,count,dsn,stack,start_index=0):
    if not 1<=count<=4:raise ValueError("replica budget 1-4")
    allowed={"SYSTEMROOT","WINDIR","TEMP","TMP","SYSTEMDRIVE","COMSPEC","PATH"}
    env={k:v for k,v in os.environ.items() if k.upper() in allowed}
    env["COMPOSER_POSTGRES_DSN"]=dsn
    identity=os.environ.get("COMPOSER_POSTGRES_CLUSTER_ID")
    if identity is not None:
        if not re.fullmatch(r"[1-9][0-9]{0,19}",identity):raise ValueError("invalid HA cluster identity")
        env["COMPOSER_POSTGRES_CLUSTER_ID"]=identity
    replicas=[]
    for i in range(count):
        p=subprocess.Popen([sys.executable,"-I","-B",str(root/"server.py")],env=env,
            stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True,cwd=root)
        stack.callback(stop,p)
        q=queue.Queue(maxsize=1)
        threading.Thread(target=lambda child=p:q.put(child.stdout.readline()),daemon=True).start()
        try:port=int(q.get(timeout=20))
        except (ValueError,queue.Empty):raise ValueError("replica startup failed") from None
        replica=Replica(start_index+i,port,p)
        if not replica.healthy():raise ValueError("replica readiness failed")
        replicas.append(replica)
    return replicas
def public_routes(root):
    paths=decode((root/"openapi.json").read_bytes())["paths"]
    return [p for p in paths if re.fullmatch(r"/api/[a-z][a-z0-9_]*/[a-z][a-z0-9_]*",p)
        and (not p.startswith("/api/transaction/") or p=="/api/transaction/batch")]
def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("root",type=Path)
    parser.add_argument("--replicas",type=int,choices=range(1,5),default=2)
    parser.add_argument("--port",type=int,default=0)
    parser.add_argument("--max-replicas",type=int,choices=range(1,5))
    args=parser.parse_args()
    if args.max_replicas is not None and args.max_replicas<args.replicas:raise ValueError("max replicas below initial count")
    dsn=os.environ.get("COMPOSER_POSTGRES_DSN")
    token=os.environ.get("COMPOSER_POOL_TOKEN","")
    if not dsn or not re.fullmatch(r"[A-Za-z0-9_-]{32,128}",token):raise ValueError("explicit database DSN and pool token required")
    # Only the Rust compiler's private generated bundle is passed here.
    with contextlib.ExitStack() as stack:
        replicas=launch(args.root,args.replicas,dsn,stack)
        pool=Pool(replicas,public_routes(args.root))
        with server_for(pool,token,args.port) as server:
            controller=None;thread=None
            if args.max_replicas is not None and args.max_replicas>args.replicas:
                # Register successful launches with the same owned cleanup stack;
                # a failed launch is cleaned before it can be admitted.
                def factory(index):
                    with contextlib.ExitStack() as candidate:
                        r=launch(args.root,1,dsn,candidate,index)[0]
                        stack.enter_context(candidate.pop_all())
                        return r
                controller=ScaleController(pool,args.replicas,args.max_replicas,factory,lambda r:stop(r.process))
                thread=threading.Thread(target=controller.run,daemon=False);thread.start()
                pool.controller=controller
            try:
                print(json.dumps({"port":server.server_port,"replicas":len(replicas),"scope":"private loopback pool"}),flush=True)
                server.serve_forever(poll_interval=.25)
            finally:
                # Stop the scaling thread before unwinding owned process callbacks.
                if controller is not None:
                    controller.stopped.set();thread.join()
if __name__=="__main__":main()
