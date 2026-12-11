"""Select a database strategy only after independently verified paired trials."""
import math,statistics
def relational_gate(b,c):
    bmed=statistics.median(x["batch_ns"] for x in b)
    cmed=statistics.median(x["batch_ns"] for x in c)
    def p95(rows):
        ns=sorted(v for r in rows for v in r["request_ns"])
        return ns[math.ceil(len(ns)*.95)-1]
    bp,cp=p95(b),p95(c)
    wins=sum(y["batch_ns"]<x["batch_ns"] for x,y in zip(b,c))
    ok=all(x["all_crud_routes_exercised"] and x["independent_database_rows_checked"] for x in b+c)
    return {"admitted":bool(ok and bmed>0 and cmed<=.85*bmed and cp<=1.10*bp and wins>=math.ceil(len(b)*2/3)),
        "baseline_median_ns":bmed,"candidate_median_ns":cmed,"baseline_p95_ns":bp,"candidate_p95_ns":cp,
        "paired_wins":wins,"pairs":len(b),"median_reduction_pct":round(100*(1-cmed/bmed),2)}
def tune(stage,contract,pairs):
    if not 3<=pairs<=7:raise ValueError("pairs must be 3-7")
    model,oracle=contract["model"],contract["acceptance"]
    # Select only frequently exercised equality filters from the independent
    # request workload (never expected response values).
    frequencies={}
    for case in oracle["cases"]:
        parts=case["path"].split("/")
        if len(parts)==4 and parts[1]=="api" and parts[3].startswith("by_"):
            table,col=parts[2],parts[3][3:]
            if col!="id" and col in model["schema"]["tables"].get(table,{}).get("columns",{}):
                frequencies[table,col]=frequencies.get((table,col),0)+1
    indexes=[list(k) for k,v in sorted(frequencies.items(),key=lambda x:(-x[1],x[0]))[:16] if v>=2]
    server=stage/"server.py"
    original=server.read_bytes()
    marker=b"TUNING_INDEXES=None"
    if original.count(marker)!=1:raise ValueError("missing compiler tuning marker")
    configured=original.replace(marker,b"TUNING_INDEXES="+json.dumps(indexes,separators=(",",":")).encode())
    # Private benchmark stage. Only a fixed literal changes, not SQL or code.
    server.write_bytes(configured)
    try:
        verify(stage,model,oracle,"baseline",True);verify(stage,model,oracle,"indexed_cache",True)
        b=[];c=[]
        for i in range(pairs):
            order=[("baseline",b),("indexed_cache",c)]
            if i%2:order.reverse()
            for mode,target in order:target.append(verify(stage,model,oracle,mode,True))
        gate=relational_gate(b,c)
        selected="indexed_cache" if gate["admitted"] else "baseline"
        report={"selected":selected,"indexes":indexes if gate["admitted"] else [],"candidate_indexes":indexes,
                "baseline":b,"candidate":c,"gate":gate,"scope":"fresh local SQLite, original HTTP and final row oracle"}
        return report
    finally:server.write_bytes(original)
