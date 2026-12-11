# Appended to the two existing trusted transport and runner modules.
class IndependentRecordMismatch(ValueError): pass

def verify_native_reviewed(bundle, request):
    import hashlib
    oracle=request["acceptance"]
    if type(oracle) is not dict or set(oracle)!={"records","expected_records"}:
        raise ValueError("expected independent record contract")
    records,expected=oracle["records"],oracle["expected_records"]
    if type(records) is not list or type(expected) is not list or not 1<=len(records)<=8 or len(records)!=len(expected):
        raise ValueError("invalid record contract")
    proof=json.loads((bundle/"composer-contract-batch-evidence.json").read_text(encoding="utf-8"))
    aliases=[s["alias"] for s in proof["steps"]]
    arity={s["alias"]:len(s["verification"]["target_signature"].split("(",1)[1].split(")",1)[0].split(",")) for s in proof["steps"]}
    encoded=[]
    for row in records:
        if type(row) is not dict or set(row)!=set(aliases):
            raise ValueError("record must cover every verified component")
        values=[]
        for name in aliases:
            if type(row[name]) is not list or len(row[name])!=arity[name]:
                raise ValueError("expected argument list")
            values.extend(row[name])
        encoded.append(encode_record(values))
    source=compile_transport(request["package"],proof,request["outputs"])
    bridge=bundle/"src"/"main.rs"
    with bridge.open("x",encoding="utf-8") as f: f.write(source)
    inventory_path=Path(request["inventory"])
    if inventory_path.stat().st_size>8*1024*1024: raise ValueError("inventory exceeds bound")
    inventory=json.loads(inventory_path.read_text(encoding="utf-8"))
    rows=run_reviewed_rust(bundle,Path(request["cache"]),inventory,encoded,request["image"])
    if json.dumps(rows,sort_keys=True)!=json.dumps(expected,sort_keys=True):
        raise IndependentRecordMismatch("independent Rust runtime records differ")
    return {"independent_records_verified":True,"records":len(rows),"contracts":len(aliases),
            "transport_sha256":hashlib.sha256(bridge.read_bytes()).hexdigest(),"observed_records":rows}
def main_reviewed():
    import sys
    try:
        print(json.dumps(verify_native_reviewed(Path(sys.argv[1]),json.load(sys.stdin))))
    except IndependentRecordMismatch:
        sys.exit(42)
main_reviewed()
