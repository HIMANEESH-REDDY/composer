"""Resource recommendations from explicit, bounded utilization samples.
SQLite is a single-writer release; never recommend horizontal replicas."""
import math
def resource_plan(proof,usage):
    if type(usage) is not dict or set(usage)!={"release","current","samples"} or usage["release"]!=proof["release"]:
        raise ValueError("usage must match verified release")
    current=usage["current"]
    if type(current) is not dict or set(current)!={"cpu_request_m","cpu_limit_m","memory_request_mib","memory_limit_mib"}:
        raise ValueError("invalid resource envelope")
    def integer(v,lo,hi):
        if type(v) is not int or not lo<=v<=hi:raise ValueError("invalid usage number")
        return v
    cr=integer(current["cpu_request_m"],50,4000);cl=integer(current["cpu_limit_m"],cr,4000)
    mr=integer(current["memory_request_mib"],64,4096);ml=integer(current["memory_limit_mib"],mr,4096)
    samples=usage["samples"]
    if type(samples) is not list or not 3<=len(samples)<=60:raise ValueError("3-60 samples required")
    cpu=[];memory=[]
    for row in samples:
        if type(row) is not dict or set(row)!={"cpu_m","memory_mib"}:raise ValueError("invalid usage sample")
        cpu.append(integer(row["cpu_m"],0,8000));memory.append(integer(row["memory_mib"],0,8192))
    def recommend(values,request,limit,cap,quantum):
        # No automatic downsizing on a short measurement window.
        peak=max(values)
        sustained=sum(v*100>=request*80 for v in values)>=math.ceil(len(values)*2/3)
        near_limit=peak*100>=limit*90
        target=max(request,math.ceil(peak*1.25/quantum)*quantum) if sustained or near_limit else request
        target=min(cap,target)
        return target,max(limit,min(cap,math.ceil(target*1.25/quantum)*quantum)) if target>request else limit
    nr,nl=recommend(cpu,cr,cl,4000,50);nm,nml=recommend(memory,mr,ml,4096,64)
    return {"release":proof["release"],"replicas":1,"samples":len(samples),"observed_peak":{"cpu_m":max(cpu),"memory_mib":max(memory)},
        "current":current,"proposed":{"cpu_request_m":nr,"cpu_limit_m":nl,"memory_request_mib":nm,"memory_limit_mib":nml},
        "action":"review_vertical_increase" if (nr,nl,nm,nml)!=(cr,cl,mr,ml) else "hold",
        "horizontal_scaling":"blocked_single_writer_sqlite","applied":False,
        "performance_verified":False,"scope":"caller-supplied measurements; requires health and acceptance before deployment"}
