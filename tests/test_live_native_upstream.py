"""Independent native upstream construction acceptance; local model and real Docker.
Run only with sufficient free RAM. No oracle is sent to the model.
"""
import json,sys,tempfile,subprocess,zlib,shutil
from pathlib import Path
from test_pinned_public_multifile import CACHE,run
from test_contract_driven_public import candidate
from test_contract_driven_multicapability_public import snapshot

def main():
    binary=Path(sys.argv[1]).resolve(strict=True);model=sys.argv[2]
    with tempfile.TemporaryDirectory(prefix="composer-native-upstream-") as tmp:
        root=Path(tmp);target=root/"target";(target/"src").mkdir(parents=True);(target/"tests").mkdir()
        (target/"Cargo.toml").write_text('[package]\nname="native_archive"\nversion="0.1.0"\nedition="2024"\n',encoding="utf-8")
        (target/"src/lib.rs").write_text("// Reviewed integration target.\n",encoding="utf-8")
        (target/"tests/title.rs").write_text('use native_archive::title_similarity;\n#[test] fn oracle(){assert_eq!(title_similarity("abc","abc"),1.0);assert_eq!(title_similarity("abc","xyz"),0.0);assert!((title_similarity("MARTHA","MARHTA")-17.0/18.0).abs()<1e-12);}\n',encoding="utf-8")
        (target/"tests/checksum.rs").write_text('use native_archive::document_checksum;\n#[test] fn oracle(){assert_eq!(document_checksum(b""),1);assert_eq!(document_checksum(b"123456789"),0x091e01de);}\n',encoding="utf-8")
        inventory={"schema_version":2,"archive_sha256":{"strsim@0.11.1":"7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f","adler2@2.0.1":"320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa"},"approved_sources":[candidate("strsim","0.11.1",s,"https://github.com/rapidfuzz/strsim-rs","76c5a900e6e12cfc605eee5ab6e36300384c8682") for s in ("jaro","jaro_winkler","sorensen_dice","normalized_levenshtein")]+[candidate("adler2","2.0.1","adler32_slice","https://github.com/oyvindln/adler2","89a031a0f42eeff31c70dc598b398cbf31f1680f")]}
        inv=root/"inventory.json";inv.write_text(json.dumps(inventory),encoding="utf-8")
        dest=root/"published";req=root/"request.json"
        examples=[("abc","abc","annual report",1000),("MARTHA","MARHTA","123456789",944),("abc","xyz","other",0)]
        config={"construction":{"requirement":"Build a stateless Rust document integrity library. Expose title_similarity, comparing two read-only UTF-8 titles with standard Jaro similarity without a Winkler prefix bonus as a double-precision floating-point score. Expose document_checksum, calculating the Adler-32 checksum of a read-only byte slice and returning a 32-bit unsigned integer.","contracts":{"title_similarity":"tests/title.rs","document_checksum":"tests/checksum.rs"},"target":str(target),"inventory":str(inv),"registry_cache":str(CACHE),"license_reviewed":True,"package":"native_archive","outputs":{"title_similarity":{"field":"similarity_milli","scale":1000},"document_checksum":{"field":"fingerprint"}},"rust_image":run("docker","image","inspect","rust:1.99-slim","--format","{{.Id}}").stdout.strip()},"acceptance":{"records":[{"title_similarity":[a,b],"document_checksum":[c]} for a,b,c,_ in examples],"expected_records":[{"similarity_milli":d,"fingerprint":zlib.adler32(c.encode())} for _,_,c,d in examples]},"destination":str(dest)}
        before=snapshot(target)
        req.write_text(json.dumps(config),encoding="utf-8")
        exe=root/binary.name;shutil.copy2(binary,exe)
        proc=subprocess.run([str(exe),model,str(req)],capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=900)
        if proc.returncode: raise RuntimeError(proc.stderr[-5000:])
        proof=json.loads(proc.stdout)
        assert proof["runtime"]["transport"]["records"]==3
        assert proof["runtime"]["transport"]["contracts"]==2
        assert proof["runtime"]["transport"]["independent_records_verified"] is True
        assert proof["whole_architecture_verified"] is False
        assert dest.joinpath("reviewed-rust/src/main.rs").is_file()
        assert dest.joinpath("architecture-plan.json").is_file()
        assert snapshot(target)==before
        print(json.dumps({"native_upstream":True,"contracts":2,"records":3,"original_preserved":True,"published":True}),flush=True)
if __name__=="__main__":main()
