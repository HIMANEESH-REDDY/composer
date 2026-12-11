# PostgreSQL storage adapter for the fixed relational HTTP runtime.
# Provision schema with schema.sql using an administrator before launching.
# The service uses a separately granted, non-owner role; DSN is environment-only.
import os
import re
import psycopg
from psycopg.conninfo import conninfo_to_dict
from psycopg.rows import dict_row

INTEGRITY_ERRORS=(psycopg.IntegrityError,)
DATABASE_ERRORS=(psycopg.Error,)

class PgAdapter:
    def __init__(self,db): self.db=db
    def execute(self,sql,args=()):
        # The shared runtime builds SQL only from compiler-validated identifiers.
        # All values are separately bound by psycopg.
        return self.db.execute(sql.replace("?", "%s"),args)

def ha_config(dsn,expected):
    """Opt-in physical-cluster client failover, never server promotion."""
    if expected is None:return None
    if not re.fullmatch(r"[1-9][0-9]{0,19}",expected):
        raise ValueError("invalid PostgreSQL cluster identity")
    cfg=conninfo_to_dict(dsn)
    if not cfg.get("dbname") or not cfg.get("user") or cfg.get("service") or cfg.get("hostaddr"):
        raise ValueError("HA requires explicit database, user and host list")
    hosts=cfg.get("host","").split(",")
    ports=cfg.get("port","5432").split(",")
    if len(ports)==1:ports=ports*len(hosts)
    if not 2<=len(hosts)<=3 or len(ports)!=len(hosts) or any(not h or h.startswith(("/", "@")) for h in hosts):
        raise ValueError("HA requires two or three explicit TCP endpoints")
    if any(not p.isdecimal() or not 1<=int(p)<=65535 for p in ports) or len(set(zip(hosts,ports)))!=len(hosts):
        raise ValueError("invalid HA endpoint list")
    if any(h not in ("127.0.0.1","localhost","::1") for h in hosts) and cfg.get("sslmode")!="verify-full":
        raise ValueError("non-loopback HA requires TLS verify-full")
    if os.environ.get("COMPOSER_2PC_TOKEN") or os.environ.get("COMPOSER_2PC_SERVICE"):
        raise ValueError("HA client mode does not yet support 2PC participants")
    return expected

def pg_assert_primary(db):
    expected=os.environ.get("COMPOSER_POSTGRES_CLUSTER_ID")
    if expected is None:return
    row=db.execute("""SELECT system_identifier::text AS cluster_id,
        pg_is_in_recovery() AS recovery,
        current_setting('transaction_read_only') AS read_only
        FROM pg_catalog.pg_control_system()""").fetchone()
    if row!={"cluster_id":expected,"recovery":False,"read_only":"off"}:
        raise psycopg.OperationalError("database primary identity or writability rejected")

def pg_connect():
    dsn=os.environ.get("COMPOSER_POSTGRES_DSN")
    if not dsn: raise ValueError("COMPOSER_POSTGRES_DSN required")
    identity=ha_config(dsn,os.environ.get("COMPOSER_POSTGRES_CLUSTER_ID"))
    options="-c search_path=pg_catalog,public -c statement_timeout=5000 -c lock_timeout=3000"
    if identity is None:
        return psycopg.connect(dsn,connect_timeout=5,row_factory=dict_row,options=options)
    db=psycopg.connect(dsn,connect_timeout=2,row_factory=dict_row,options=options,
        target_session_attrs="read-write")
    try:
        with db.transaction():
            pg_assert_primary(db)
            pg_catalog(db)
    except BaseException:
        db.close()
        raise
    return db

def pg_business_catalog(db):
    expected=CONFIG.get("pg_business")
    if expected is None:return
    if os.environ.get("COMPOSER_2PC_TOKEN") or os.environ.get("COMPOSER_2PC_SERVICE") or os.environ.get("COMPOSER_POSTGRES_CLUSTER_ID"):
        raise ValueError("experimental aggregate candidate excludes 2PC and HA")
    functions=db.execute("""SELECT p.proname,p.prosrc,p.prosecdef,p.provolatile,p.proconfig,
        p.pronargs,p.prorettype='pg_catalog.trigger'::regtype AS trigger_result,
        pg_has_role(p.proowner,'MEMBER') AS owns_function
        FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace
        WHERE n.nspname='composer_business'""").fetchall()
    if len(functions)!=2 or {f["proname"]:f["prosrc"] for f in functions}!=expected:
        raise ValueError("aggregate function drift")
    for f in functions:
        if not f["prosecdef"] or f["provolatile"]!="v" or f["proconfig"]!=["search_path=pg_catalog"] or f["pronargs"]!=0 or not f["trigger_result"] or f["owns_function"]:
            raise ValueError("aggregate function security drift")
    guard=db.execute("""SELECT pg_has_role(c.relowner,'MEMBER') AS owns_guard,
        has_schema_privilege(current_user,n.oid,'USAGE,CREATE') AS schema_access,
        has_table_privilege(current_user,c.oid,'SELECT,INSERT,UPDATE,DELETE,TRUNCATE,REFERENCES,TRIGGER') AS guard_access
        FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
        WHERE n.nspname='composer_business' AND c.relname='writer_guard' AND c.relkind='r'""").fetchone()
    if not guard or any(guard.values()):raise ValueError("aggregate guard privilege drift")
    rows=db.execute("""SELECT c.relname,t.tgname,t.tgtype,t.tgenabled,t.tgqual IS NULL AS unconditional,
        pn.nspname AS function_schema,p.proname,t.tgnargs,
        has_table_privilege(current_user,c.oid,'TRUNCATE,TRIGGER') AS elevated_dml
        FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid
        JOIN pg_namespace n ON n.oid=c.relnamespace JOIN pg_proc p ON p.oid=t.tgfoid
        JOIN pg_namespace pn ON pn.oid=p.pronamespace
        WHERE n.nspname='public' AND NOT t.tgisinternal""").fetchall()
    observed={(r["relname"],r["tgname"],r["tgtype"],r["tgenabled"],r["unconditional"],r["function_schema"],r["proname"],r["tgnargs"],r["elevated_dml"]) for r in rows}
    required={(table,name,kind,"A",True,"composer_business",func,0,False)
        for table in CONFIG["schema"]["tables"]
        for name,kind,func in (("composer_business_lock",62,"lock_writer"),("composer_business_check",60,"check_rules"))}
    if observed!=required or len(rows)!=len(required):raise ValueError("aggregate trigger drift")

def pg_catalog(db):
    pg_business_catalog(db)
    role=db.execute("""SELECT r.rolsuper,r.rolcreaterole,r.rolcreatedb,
        has_schema_privilege(current_user,'public','CREATE') AS schema_create
        FROM pg_roles r WHERE r.rolname=current_user""").fetchone()
    if not role or any(role.values()):raise ValueError("service database role is too privileged")
    actual={r["relname"] for r in db.execute("""SELECT c.relname FROM pg_class c
        JOIN pg_namespace n ON n.oid=c.relnamespace
        WHERE n.nspname='public' AND c.relkind IN ('r','p','v','m','f')""")}
    if actual!=set(CONFIG["schema"]["tables"]):raise ValueError("table drift")
    for name,table in CONFIG["schema"]["tables"].items():
        columns=db.execute("""SELECT a.attname, a.atttypid, a.atttypmod,a.attnotnull,
            a.attgenerated,a.attidentity,pg_has_role(c.relowner,'MEMBER') AS owner
            FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid
            JOIN pg_namespace n ON n.oid=c.relnamespace
            WHERE n.nspname='public' AND c.relname=%s AND a.attnum>0 AND NOT a.attisdropped""",(name,)).fetchall()
        types={"integer":20,"text":25,"boolean":16}
        observed={r["attname"]:(r["atttypid"],r["atttypmod"],r["attnotnull"],r["attgenerated"],r["attidentity"],r["owner"]) for r in columns}
        expected={k:(types[v["kind"]],-1,True,"","",False) for k,v in table["columns"].items()}
        if observed!=expected:raise ValueError("column or ownership drift")
        pk=db.execute("""SELECT a.attname FROM pg_index i JOIN pg_class c ON c.oid=i.indrelid
            JOIN pg_namespace n ON n.oid=c.relnamespace
            CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY k(num,ord)
            JOIN pg_attribute a ON a.attrelid=c.oid AND a.attnum=k.num
            WHERE n.nspname='public' AND c.relname=%s AND i.indisprimary AND k.ord<=i.indnkeyatts ORDER BY k.ord""",(name,)).fetchall()
        if [r["attname"] for r in pk]!=table["primary_key"]:raise ValueError("primary key drift")
        fks=db.execute("""SELECT a.attname AS col,p.relname AS parent,b.attname AS target,
            pn.nspname AS parent_schema,k.confdeltype,k.confupdtype,k.convalidated,k.condeferrable,
            cardinality(k.conkey) AS count
            FROM pg_constraint k JOIN pg_class c ON c.oid=k.conrelid
            JOIN pg_namespace n ON n.oid=c.relnamespace JOIN pg_class p ON p.oid=k.confrelid
            JOIN pg_namespace pn ON pn.oid=p.relnamespace
            JOIN pg_attribute a ON a.attrelid=c.oid AND a.attnum=k.conkey[1]
            JOIN pg_attribute b ON b.attrelid=p.oid AND b.attnum=k.confkey[1]
            WHERE n.nspname='public' AND c.relname=%s AND k.contype='f'""",(name,)).fetchall()
        observed_fk={(r["col"],r["parent"],r["target"],r["parent_schema"],r["confdeltype"],r["confupdtype"],r["convalidated"],r["condeferrable"],r["count"]) for r in fks}
        expected_fk={(f["column"],f["references"],"id","public","r","a",True,False,1) for f in CONFIG["foreign_keys"] if f["table"]==name}
        if observed_fk!=expected_fk or len(fks)!=len(expected_fk):raise ValueError("foreign key drift")

# Each generated HTTPServer is single-threaded: one reusable connection is
# enough. Control/2PC operations retain dedicated fresh connections.
from contextlib import contextmanager
class PgSession:
    def __init__(self,connect,guard=None):self.connect=connect;self.db=None;self.guard=guard
    def close(self):
        if self.db is not None:
            db,self.db=self.db,None
            db.close()
    @contextmanager
    def transaction(self):
        if self.db is None or self.db.closed or self.db.broken:
            self.close()
            self.db=self.connect()
        try:
            with self.db.transaction():
                if self.guard is not None:self.guard(self.db)
                yield self.db
        except BaseException:
            # Do not retry a failed transaction or ambiguous commit.
            # Discard the connection even after an ordinary constraint error.
            self.close()
            raise
PG_SESSION=PgSession(pg_connect,pg_assert_primary)
def database_health(_database):
    with PG_SESSION.transaction() as db:
        if db.execute("SELECT 1 AS ready").fetchone()!={"ready":1}:raise ValueError("database unavailable")
def execute_request(_database,route,data):
    if route.get("control"):
        return tx_request(route["control"],data)
    with PG_SESSION.transaction() as db:
        if route.get("batch"):
            return run_batch(db,data)
        check(data,route["request"])
        return perform(PgAdapter(db),route,data)

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--port",type=int,default=0)
    args=parser.parse_args()
    with pg_connect() as db: pg_catalog(db); tx_startup(db)
    with HTTPServer(("127.0.0.1",args.port),Handler) as server:
        server.database=None
        try:
            print(server.server_port,flush=True)
            server.serve_forever()
        finally:PG_SESSION.close()
