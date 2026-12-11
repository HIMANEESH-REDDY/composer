"""Generated SQLite read-cache and index controls using real databases."""
import importlib.util,sys,tempfile,time,sqlite3,json
from pathlib import Path
server=Path(sys.argv[1])
spec=importlib.util.spec_from_file_location("generated_runtime",server)
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
route=m.CONFIG["routes"]["/api/notes/by_label"]
m.TUNING_INDEXES=[["notes","label"]]
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp)
    a=root/"baseline.sqlite";b=root/"candidate.sqlite"
    m.initialize(a,"baseline");m.initialize(b,"indexed_cache")
    rows=[(i,"needle" if i==20000 else "other") for i in range(1,20001)]
    req={"limit":1,"offset":0,"match_value":"needle"}
    for db in [a,b]:
        with m.closing(sqlite3.connect(db)) as c,c:c.executemany("INSERT INTO notes VALUES (?,?)",rows)
    def plan(path):
        with m.closing(sqlite3.connect(path)) as c:
            return [r[3] for r in c.execute("EXPLAIN QUERY PLAN SELECT * FROM notes WHERE label=? ORDER BY id LIMIT 1",("needle",))]
    before=plan(a);after=plan(b)
    assert any("SCAN" in line for line in before),before
    assert any("SEARCH" in line and "composer_idx_0" in line for line in after),after
    # Compare fixed generated query logic with independent expected result.
    def bench(path):
        with m.closing(m.connect(path)) as c:
            start=time.perf_counter_ns()
            for _ in range(100):
                assert m.perform_query(c,route,req)==[{"id":20000,"label":"needle"}]
            return time.perf_counter_ns()-start
    baseline=[];candidate=[]
    for i in range(3):
        if i%2:candidate.append(bench(b));baseline.append(bench(a))
        else:baseline.append(bench(a));candidate.append(bench(b))
    cache=m.ReadCache(b)
    try:
        for _ in range(3):assert cache.read(route,req)==[{"id":20000,"label":"needle"}]
        assert cache.hits==1 and cache.misses==2
        # External writer, not through runtime, must invalidate cached reads.
        with m.closing(sqlite3.connect(b)) as c,c:c.execute("UPDATE notes SET label='changed' WHERE id=20000")
        assert cache.read(route,req)==[]
        assert cache.invalidations==1
        read=m.CONFIG["routes"]["/api/notes/read"]
        for _ in range(3):assert cache.read(read,{"id":20000})=={"id":20000,"label":"changed"}
        write=m.CONFIG["routes"]["/api/notes/update"]
        m.execute_request(b,write,{"id":20000,"label":"again"})
        assert cache.read(read,{"id":20000})=={"id":20000,"label":"again"}
        assert cache.invalidations==2
        try:cache.read(write,{"id":20000,"label":"bad"})
        except ValueError:pass
        else:raise AssertionError("write admitted to cache")
        assert cache.read(read,{"id":20000})=={"id":20000,"label":"again"}
        with m.closing(sqlite3.connect(b)) as c,c:c.execute("DELETE FROM notes WHERE id=20000")
        try:cache.read(read,{"id":20000})
        except LookupError:pass
        else:raise AssertionError("deleted cached row returned")
        assert cache.invalidations==3
    finally:cache.close()
    print(json.dumps({"baseline_plan":before,"candidate_plan":after,"baseline_ns":baseline,"candidate_ns":candidate,
        "cache_hits":cache.hits,"cache_invalidations":cache.invalidations,"independent_expected_rows":True}))
