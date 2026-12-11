"""Independent interface acceptance. Expected shapes never enter the prompt."""
import json,pathlib,sys,tempfile,subprocess,shutil

CASES=[
 ("document","Build a stateless Rust document integrity library. Expose title_similarity, comparing two read-only UTF-8 titles with standard Jaro similarity as a double-precision floating-point score. Expose document_checksum, calculating the Adler-32 checksum of a read-only byte slice and returning a 32-bit unsigned integer.",{"title_similarity":(["&str","&str"],"f64"),"document_checksum":(["&[u8]"],"u32")}),
 ("text_analysis","Build a Rust text analysis library with edit_distance, which takes two borrowed UTF-8 strings and returns their edit distance as a platform-sized unsigned integer, and identifier_start, which checks whether a Unicode character may start a programming-language identifier and returns a boolean.",{"edit_distance":(["&str","&str"],"usize"),"identifier_start":(["char"],"bool")}),
]
def main():
    source=pathlib.Path(sys.argv[1]).resolve(strict=True)
    model=sys.argv[2]
    passed=0
    with tempfile.TemporaryDirectory(prefix="composer-inferred-interface-") as tmp:
        root=pathlib.Path(tmp)
        exe=root/source.name
        shutil.copy2(source,exe)
        for name,requirement,expected in CASES:
            path=root/"requirement.txt"
            path.write_text(requirement,encoding="utf-8")
            try:
                p=subprocess.run([str(exe),model,str(path)],capture_output=True,text=True,timeout=180)
                if p.returncode: raise RuntimeError(p.stderr.strip())
                result=json.loads(p.stdout)
                actual={c["name"]:(c["inputs"],c["output"]) for c in result["components"]}
                ok=actual==expected and not result["execution_authorized"] and not result["independently_verified"]
                detail=actual
            except Exception as exc:
                ok=False
                detail=str(exc)
            passed+=int(ok)
            print(json.dumps(dict(case=name,passed=ok,detail=detail)),flush=True)
    print(f"INTERFACE ACCEPTANCE {passed}/{len(CASES)}",flush=True)
    return int(passed!=len(CASES))
if __name__=="__main__": raise SystemExit(main())
