"""Private authenticated single-replica HTTP gateway for generated graphs."""
import hmac,signal
from http.server import BaseHTTPRequestHandler,HTTPServer

def gateway(root,manifest,data,release_id,token_path,port=8080,bind="0.0.0.0",stop_event=None,on_ready=None,monitor_interval=5,inline=False):
    # The mounted Secret is read only at startup. Never log credentials.
    with token_path.open("rb") as f:token=f.read(130)
    if not re.fullmatch(rb"[A-Za-z0-9_-]{32,128}\n?",token):
        raise ValueError("invalid gateway token")
    token=token.strip()
    waves,roots,sinks=validate_manifest(manifest)
    telemetry=RuntimeTelemetry(release_id,[s["service"] for s in manifest["steps"]])
    supervisor=RuntimeSupervisor(root,manifest,data,telemetry,monitor_interval)
    with ExitStack() as stack:
        stack.callback(supervisor.close)
        supervisor.start()
        class Handler(BaseHTTPRequestHandler):
            def setup(self):
                super().setup();self.connection.settimeout(10)
            def log_message(self,*args):pass
            def reply(self,status,value):
                body=canonical(value)
                self.send_response(status)
                self.send_header("Content-Type","application/json")
                self.send_header("Cache-Control","no-store")
                self.send_header("X-Content-Type-Options","nosniff")
                self.send_header("Content-Length",str(len(body)))
                self.end_headers();self.wfile.write(body)
            def authorized(self):
                headers=self.headers.get_all("Authorization") or []
                return len(headers)==1 and hmac.compare_digest(headers[0].encode("utf-8"),b"Bearer "+token)
            def do_GET(self):
                if self.path=="/metrics":
                    if not self.authorized():
                        telemetry.denied+=1;return self.reply(401,{"error":"unauthorized"})
                    snapshot=telemetry.snapshot()
                    snapshot["mutation_fenced"]=supervisor.fence.exists()
                    return self.reply(200,snapshot)
                if self.path!="/health":return self.reply(404,{"error":"not found"})
                if supervisor.check(force=True) and not supervisor.fence.exists():
                    return self.reply(200,{"status":"ok","release":release_id,"healthy_services":len(supervisor.ports)})
                return self.reply(503,{"status":"unhealthy"})
            def do_POST(self):
                if self.path!="/execute":return self.reply(404,{"error":"not found"})
                if not self.authorized():
                    telemetry.denied+=1
                    # A bounded unread POST body can cause a Windows TCP
                    # reset on close before the client receives the 401.
                    # Discard only a well-framed small body, never parse it.
                    self.close_connection=True
                    lengths=self.headers.get_all("Content-Length") or []
                    try:
                        if not self.headers.get("Transfer-Encoding") and len(lengths)==1 and 0<int(lengths[0])<=65536:
                            self.rfile.read(int(lengths[0]))
                    except (ValueError,OSError):pass
                    return self.reply(401,{"error":"unauthorized"})
                if self.headers.get("Transfer-Encoding") or self.headers.get_content_type()!="application/json":
                    return self.reply(415,{"error":"expected JSON"})
                try:
                    lengths=self.headers.get_all("Content-Length") or []
                    if len(lengths)!=1 or not 0<int(lengths[0])<=65536:raise ValueError("invalid length")
                    request=load(self.rfile.read(int(lengths[0])))
                    if type(request) is not dict:raise ValueError("request object required")
                except (ValueError,UnicodeError,TimeoutError):
                    return self.reply(400,{"error":"invalid request"})
                # Serialize mutations. Never automatically retry a partially
                # completed request or expose verifier errors to clients.
                # Validate every root before taking the durable fence; bad
                # client input must not block a healthy release.
                try:
                    if len(roots)>1 and set(request)!=set(roots):raise ValueError("invalid roots")
                    for step in waves[0]:prepare(root,step,{},request,roots)
                except (ValueError,KeyError,TypeError):
                    return self.reply(400,{"error":"invalid request"})
                if supervisor.fence.exists():return self.reply(503,{"error":"execution fenced; operator reconciliation required"})
                if not supervisor.check(force=True):return self.reply(503,{"error":"service unavailable"})
                trace=uuid.uuid4().hex;started=time.monotonic()
                try:
                    supervisor.begin(trace)
                    result=execute_requests(root,[request],waves,roots,sinks,supervisor.ports,
                        lambda service,outcome,elapsed:telemetry.span(trace,service,outcome,elapsed),inline=inline)
                    supervisor.commit()
                except Exception:
                    telemetry.request(trace,False,time.monotonic()-started)
                    telemetry.event("execution_blocked",trace=trace,cause="ambiguous_execution")
                    return self.reply(503,{"error":"execution failed; outcome may be partial"})
                telemetry.request(trace,True,time.monotonic()-started)
                return self.reply(200,result["responses"][0])
        with HTTPServer((bind,port),Handler) as server:
            if on_ready:on_ready(server.server_port)
            else:emit({"gateway_ready":True,"release":release_id,"port":server.server_port})
            if stop_event is None:
                signal.signal(signal.SIGTERM,lambda *_: (_ for _ in ()).throw(SystemExit(0)))
            server.timeout=min(0.5,monitor_interval)
            while stop_event is None or not stop_event.is_set():
                supervisor.check()
                server.handle_request()
