"""Bounded payload-free telemetry and process recovery."""
import time
from collections import deque
class RuntimeTelemetry:
    def __init__(self,release,services):
        self.release=release;self.session=uuid.uuid4().hex
        self.services={s:{"calls":0,"errors":0,"latency_ms_sum":0} for s in services}
        self.requests=0;self.errors=0;self.denied=0
        self.restarts=0;self.health_state="starting";self.diagnosis="none"
        self.window=deque(maxlen=32);self.events=deque(maxlen=128)
        self.lock=threading.Lock()
    def event(self,kind,**fields):
        with self.lock:
            event={"event":kind,"release":self.release,"session":self.session,
                "time_unix_ms":int(time.time()*1000),**fields}
            self.events.append(event)
            print(json.dumps(event,separators=(",",":")),file=sys.stderr,flush=True)
    def span(self,trace,service,outcome,elapsed):
        ms=min(3600000,max(0,round(elapsed*1000)))
        with self.lock:
            item=self.services[service];item["calls"]+=1
            item["errors"]+=int(outcome!="ok");item["latency_ms_sum"]+=ms
        self.event("service_span",trace=trace,service=service,outcome=outcome,latency_ms=ms)
    def request(self,trace,ok,elapsed):
        ms=min(3600000,max(0,round(elapsed*1000)))
        with self.lock:
            self.requests+=1;self.errors+=int(not ok);self.window.append((ok,ms))
        self.event("request_complete",trace=trace,outcome="ok" if ok else "failed",latency_ms=ms)
    def snapshot(self):
        with self.lock:
            window=list(self.window);n=len(window);bad=sum(not ok for ok,_ in window);slow=sum(ms>=2000 for _,ms in window)
            anomalies=[]
            if n>=5 and bad*5>=n:anomalies.append("elevated_error_rate")
            if n>=5 and slow*5>=n:anomalies.append("elevated_latency")
            if self.health_state!="healthy":anomalies.append("service_health_degraded")
            return {"release":self.release,"session":self.session,"requests":self.requests,"errors":self.errors,
                "denied":self.denied,"services":{s:dict(v) for s,v in self.services.items()},
                "window":{"samples":n,"errors":bad,"slow":slow,"slow_threshold_ms":2000},
                "anomalies":anomalies,"health":self.health_state,"diagnosis":self.diagnosis,
                "restart_attempts":self.restarts,"events":list(self.events)}

class RuntimeSupervisor:
    def __init__(self,root,manifest,data,telemetry,interval=5):
        self.root=root;self.manifest=manifest;self.data=data;self.t=telemetry
        self.interval=interval;self.next_check=0;self.last_restart=-1e30
        self.stack=ExitStack();self.ports={};self.processes={};self.max_restarts=2
        self.fence=data/"composer-pending-execution.json"
    def start(self):
        with ExitStack() as launch:
            ports,processes=start_services(self.root,self.manifest,self.data,launch,environment())
            health(ports,processes)
            self.stack=launch.pop_all()
        self.ports=ports;self.processes=processes
        self.t.health_state="healthy";self.t.diagnosis="none"
        self.t.event("runtime_ready",services=len(ports))
    def close(self):
        self.stack.close()
    def check(self,force=False):
        now=time.monotonic()
        if not force and now<self.next_check:return self.t.health_state=="healthy"
        self.next_check=now+self.interval
        dead=[s for s,p in self.processes.items() if p.poll() is not None]
        if dead or not self.processes:
            self.t.health_state="degraded";self.t.diagnosis="child_process_exit"
            if self.t.restarts>=self.max_restarts:
                self.t.diagnosis="restart_budget_exhausted";return False
            if now-self.last_restart<self.interval:return False
            self.last_restart=now;self.t.restarts+=1
            self.t.event("recovery_started",cause="child_process_exit",services=dead,attempt=self.t.restarts)
            # Single-threaded gateway: no request is in flight. Reuse the
            # same persistent files; never replay a previous request.
            try:
                self.stack.close();self.ports={};self.processes={}
                self.start()
            except Exception:
                self.t.health_state="degraded";self.t.diagnosis="restart_failed"
                self.t.event("recovery_failed",attempt=self.t.restarts)
                return False
            self.t.event("recovery_complete",attempt=self.t.restarts)
            return True
        try:health(self.ports,self.processes)
        except Exception:
            if self.t.health_state!="degraded" or self.t.diagnosis!="health_probe_failed":
                self.t.event("health_failed",cause="health_probe_failed")
            self.t.health_state="degraded";self.t.diagnosis="health_probe_failed"
            return False
        if self.t.health_state!="healthy":self.t.event("health_restored")
        self.t.health_state="healthy";self.t.diagnosis="none";return True
    def begin(self,trace):
        # Durable fence prevents subsequent mutations after ambiguous execution.
        with self.fence.open("xb") as f:
            f.write(canonical({"trace":trace,"release":self.t.release}))
            f.flush();os.fsync(f.fileno())
    def commit(self):
        self.fence.unlink()
