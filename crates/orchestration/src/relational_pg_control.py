# Opt-in local 2PC participant interface. A receipt is committed atomically
# with the mutation batch, so lost commit responses are distinguishable from
# missing prepared transactions. The control token is never embedded in drafts.
import hashlib
import hmac
import re
from psycopg import sql as pg_sql

def tx_config():
    token=os.environ.get("COMPOSER_2PC_TOKEN","")
    service=os.environ.get("COMPOSER_2PC_SERVICE","")
    if not token and not service:return None
    if not re.fullmatch(r"[0-9a-f]{64}",token) or not re.fullmatch(r"[a-z][a-z0-9_]{0,47}",service):
        raise ValueError("invalid 2PC service configuration")
    return token,service

def authorize_control(headers):
    config=tx_config()
    supplied=headers.get_all("Authorization") or []
    return config is not None and len(supplied)==1 and hmac.compare_digest(supplied[0],"Bearer "+config[0])

def canonical_tx(value):
    return json.dumps(value,sort_keys=True,separators=(",",":"),ensure_ascii=True)

def validate_batch(data):
    if type(data) is not list or not 1<=len(data)<=16:raise ValueError("batch requires 1-16 operations")
    for item in data:
        if type(item) is not dict or set(item)!={"path","request"} or type(item["path"]) is not str:
            raise ValueError("invalid batch item")
        target=CONFIG["routes"].get(item["path"])
        if not target or target.get("operation") not in ("create","update","delete"):
            raise ValueError("batch permits mutation routes only")
        check(item["request"],target["request"])

def run_batch(db,data):
    validate_batch(data)
    return [perform(PgAdapter(db),CONFIG["routes"][item["path"]],item["request"]) for item in data]

def tx_startup(db):
    if tx_config() is None:return
    if int(db.execute("SHOW max_prepared_transactions").fetchone()["max_prepared_transactions"])<2:
        raise ValueError("prepared transactions disabled")
    # This table is provisioned by the separate owner, outside public schema.
    role=db.execute("""SELECT pg_has_role(c.relowner,'MEMBER') AS owns_table,
        has_schema_privilege(current_user,'composer_tx','CREATE') AS creates,
        has_table_privilege(current_user,c.oid,'UPDATE') AS updates,
        has_table_privilege(current_user,c.oid,'DELETE') AS deletes,
        has_table_privilege(current_user,c.oid,'TRUNCATE') AS truncates,
        has_table_privilege(current_user,c.oid,'SELECT') AS reads,
        has_table_privilege(current_user,c.oid,'INSERT') AS inserts
        FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
        WHERE n.nspname='composer_tx' AND c.relname='receipts' AND c.relkind='r'""").fetchone()
    if not role or any(role[k] for k in ("owns_table","creates","updates","deletes","truncates")) or not role["reads"] or not role["inserts"]:
        raise ValueError("invalid receipt privileges")
    db.execute("SELECT gid,digest FROM composer_tx.receipts LIMIT 0")

def tx_request(action,data):
    config=tx_config()
    if config is None:raise ValueError("2PC disabled")
    expected={"service","transaction","digest"}|({"batch"} if action=="prepare" else set())
    if type(data) is not dict or set(data)!=expected or data["service"]!=config[1]:
        raise ValueError("invalid control request")
    for key,size in (("transaction",32),("digest",64)):
        if type(data[key]) is not str or not re.fullmatch(r"[0-9a-f]{"+str(size)+r"}",data[key]):
            raise ValueError("invalid transaction identity")
    if action=="prepare":
        validate_batch(data["batch"])
        if hashlib.sha256(canonical_tx(data["batch"]).encode()).hexdigest()!=data["digest"]:
            raise ValueError("batch digest mismatch")
    gid="composer_"+hashlib.sha256((data["service"]+":"+data["transaction"]+":"+data["digest"]).encode()).hexdigest()
    digest=data["digest"]
    def state(db):
        row=db.execute("SELECT digest FROM composer_tx.receipts WHERE gid=%s",(gid,)).fetchone()
        prepared=db.execute("SELECT count(*) AS n FROM pg_prepared_xacts WHERE gid=%s AND owner=current_user AND database=current_database()",(gid,)).fetchone()["n"]
        if row is not None:
            if row["digest"]!=digest or prepared:raise ValueError("inconsistent receipt")
            return "committed"
        return "prepared" if prepared==1 else "absent"
    # COMMIT/ROLLBACK PREPARED must execute outside a transaction block.
    with pg_connect() as db:
        db.autocommit=True
        current=state(db)
        if action=="status":return {"state":current}
        if action=="commit":
            if current=="prepared":
                db.execute(pg_sql.SQL("COMMIT PREPARED {}").format(pg_sql.Literal(gid)))
            if state(db)!="committed":raise ValueError("commit not independently confirmed")
            return {"state":"committed"}
        if action=="abort":
            if current=="committed":raise ValueError("cannot abort committed transaction")
            if current=="prepared":
                db.execute(pg_sql.SQL("ROLLBACK PREPARED {}").format(pg_sql.Literal(gid)))
            if state(db)!="absent":raise ValueError("rollback not independently confirmed")
            return {"state":"absent"}
        if action!="prepare":raise ValueError("unknown action")
        if current!="absent":return {"state":current}
    # A prepared transaction holds the receipt insert and all domain mutations.
    with pg_connect() as db:
        db.execute("INSERT INTO composer_tx.receipts(gid,digest) VALUES (%s,%s)",(gid,digest))
        run_batch(db,data["batch"])
        db.execute(pg_sql.SQL("PREPARE TRANSACTION {}").format(pg_sql.Literal(gid)))
    with pg_connect() as db:
        if state(db)!="prepared":raise ValueError("prepare not confirmed")
    return {"state":"prepared"}
