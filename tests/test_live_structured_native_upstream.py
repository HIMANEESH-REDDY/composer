"""Five-language reviewed upstream pipeline. Acquire pins first; execute only in the
shared Composer Docker verifier, or in a separately isolated WSL native diagnostic.

The diagnostic uses the actual compiled Rust generator, but not Composer publication.
No network fetch is performed by diagnostic or live modes.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import urllib.request

PINS = {
    "rust": ("TheAlgorithms/Rust", "976f1cdcdab3fab85301c38b28c28e6c5c503e9a",
             "src/math/gcd_of_n_numbers.rs", "b06a4f9e1266681129b81aca837e52ee365015a0", "LICENSE", "a20869d9630087ddccd228f92199c35ee45632c9"),
    "python": ("TheAlgorithms/Python", "30507bbe41397065728167fb09aa820f9fce8dc7",
               "maths/average_mean.py", "274c434ab88540af98264ecb64e91a83c1573a68", "LICENSE.md", "de631c3ef33374d91a78dca3a656806e4e3bb890"),
    "go": ("TheAlgorithms/Go", "5ba447ec5ff3d1213de65b92e726ee74c5d5cc19",
           "math/gcd/gcditerative.go", "96c217cfae3c24e5001b3ba2cca5bcdb0cc5bed1", "LICENSE", "71b9656b7a203eb1a87bc0fb403488e26b60b4a5"),
    "cpp": ("lemire/fast_double_parser", "0f1fe9902d25847c8348e2f93ddc9dbe5521eab6",
            "include/fast_double_parser.h", "f0fdf15d53190d5f28b0e598e4b9019e74b8ed5e", "LICENSE", "3dc249d4788c94f8aded7fbd96bdc48d0f55ef36"),
    "typescript": ("TheAlgorithms/TypeScript", "19b4ced86c99815f142d4a46a028f55487b8038a",
                   "search/binary_search.ts", "cf86f39ad10a7ec298f68cdc39c9d59387f7f759", "LICENSE", "5300ae487786fb028b2af703494beb284336a765"),
}
PATHS = {"rust":"src/upstream.rs","python":"upstream.py","go":"gcd/upstream.go","cpp":"fast_double_parser.h","typescript":"upstream.ts"}
WRAPPERS = {
    "rust": {
        "Cargo.toml": '[package]\nname="gcd_stage"\nversion="0.1.0"\nedition="2021"\n',
        "src/main.rs": '''mod upstream;
use std::io::{self,Read};
fn main(){
    let mut text=String::new(); io::stdin().take(65537).read_to_string(&mut text).unwrap();
    assert!(text.len()<=65536);
    let list=text.trim().strip_prefix('[').unwrap().strip_suffix(']').unwrap();
    let values:Vec<usize>=list.split(',').map(|x|x.trim().parse().unwrap()).collect();
    assert!(!values.is_empty() && values.len()<=128 && values.iter().all(|&x|x<=1000000));
    let g=upstream::gcd(&values);
    print!("[{}",g); for x in values {print!(",{}",x);} println!("]");
}
'''},
    "python":{"main.py":'''import json,sys
from upstream import mean
def main():
    data=json.load(sys.stdin)
    print(json.dumps({"gcd":data[0],"mean":mean(data[1:])}))
if __name__=="__main__": main()
'''},
    "go":{
        "go.mod":"module reviewed.local/normalize\n\ngo 1.23\n",
        "main.go":'''package main
import ("encoding/json";"fmt";"os";"reviewed.local/normalize/gcd")
type Input struct { Gcd int64; Mean float64 }
func main(){
    var v Input
    if err:=json.NewDecoder(os.Stdin).Decode(&v);err!=nil{panic(err)}
    d:=gcd.Iterative(v.Gcd,12)
    if d<=0{panic("invalid divisor")}
    text:=fmt.Sprintf("%.8f",v.Mean/float64(d))
    if err:=json.NewEncoder(os.Stdout).Encode(map[string][]string{"args":{text}});err!=nil{panic(err)}
}
'''},
    "cpp":{
        "bridge.hpp":'#pragma once\n#include <tuple>\n#include <string>\nusing Record=std::tuple<std::string,double>;\nRecord parse(const std::string&);\n',
        "bridge.cpp":'''#include "bridge.hpp"
#include "fast_double_parser.h"
#include <stdexcept>
Record parse(const std::string& text){
    if(text.find(char(0))!=std::string::npos)throw std::invalid_argument("NUL");
    double out=0;const char* end=fast_double_parser::parse_number(text.c_str(),&out);
    if(!end||end!=text.c_str()+text.size())throw std::invalid_argument("not a complete number");
    return {text,out};
}
'''},
    "typescript":{"main.ts":'''import { readFileSync } from "node:fs";
import { binarySearchIterative } from "./upstream.ts";
const v:{result:{source:string,number:number}}=JSON.parse(readFileSync(0,"utf8"));
const value=v.result.number;
console.log(JSON.stringify({value,index:binarySearchIterative([0,1,2,3,4,5,6,7,8,9,10,12,15,18,24],value)}));
'''},
}
SCHEMA = {"header":"bridge.hpp","function":"parse","parameters":[{"kind":"text"}],
          "result":{"kind":"record","fields":[{"name":"source","schema":{"kind":"text"}},{"name":"number","schema":{"kind":"f64"}}]}}
# Independent fixed expectations, not derived from component outputs.
CASES = [
    ([12,18,24], [6,12,18,24], {"gcd":6,"mean":18.0}, {"args":["3.00000000"]}, {"result":{"source":"3.00000000","number":3.0}}, {"value":3,"index":3}),
    ([8,16,24], [8,8,16,24], {"gcd":8,"mean":16.0}, {"args":["4.00000000"]}, {"result":{"source":"4.00000000","number":4.0}}, {"value":4,"index":4}),
    ([7,14,21], [7,7,14,21], {"gcd":7,"mean":14.0}, {"args":["14.00000000"]}, {"result":{"source":"14.00000000","number":14.0}}, {"value":14,"index":None}),
]
LANGS={'rust': 'rust', 'python': 'python', 'go': 'go', 'typescript': 'type_script'}
ENTRY={"rust":"Cargo.toml","python":"main.py","go":"go.mod","typescript":"main.ts"}
IMAGE_ENV={"rust":"COMPOSER_RUST_IMAGE_ID","python":"COMPOSER_PYTHON_IMAGE_ID","go":"COMPOSER_GO_IMAGE_ID","cpp":"COMPOSER_GCC_IMAGE_ID","typescript":"COMPOSER_NODE_IMAGE_ID"}
ORDER=["rust","python","go","cpp","typescript"]

def git_blob(data):
    return hashlib.sha1(b"blob "+str(len(data)).encode()+b"\0"+data).hexdigest()
def digest(data):
    return hashlib.sha256(data).hexdigest()
def check_blob(data, expected):
    if git_blob(data)!=expected:
        raise ValueError("upstream blob hash mismatch")
def write(path,data):
    path.parent.mkdir(parents=True,exist_ok=True)
    path.write_bytes(data if isinstance(data,bytes) else data.encode())
def dump(path,value):
    write(path,json.dumps(value,indent=2))
def acquire(root):
    for lang,(repo,ref,src,sha,license_path,license_sha) in PINS.items():
        for name,expected,dest in [(src,sha,PATHS[lang]),(license_path,license_sha,"LICENSE")]:
            url=f"https://raw.githubusercontent.com/{repo}/{ref}/{name}"
            with urllib.request.urlopen(url,timeout=30) as r:
                data=r.read(2*1024*1024+1)
            if len(data)>2*1024*1024:
                raise ValueError("source exceeds bound")
            check_blob(data,expected)
            write(root/lang/dest,data)
        for name,content in WRAPPERS[lang].items():
            write(root/lang/name,content)
        print("PIN VERIFIED",lang,repo,ref,flush=True)
    dump(root/"pins.json",PINS)
def verify_sources(root):
    for lang,(_,_,_,sha,_,license_sha) in PINS.items():
        check_blob((root/lang/PATHS[lang]).read_bytes(),sha)
        check_blob((root/lang/"LICENSE").read_bytes(),license_sha)
        for name,text in WRAPPERS[lang].items():
            if (root/lang/name).read_bytes()!=text.encode():
                raise ValueError("reviewed bridge changed: "+lang+"/"+name)
def capsule(root,lang):
    folder=root/"capsules"/lang
    folder.mkdir(parents=True,exist_ok=False)
    repo,ref,_,sha,_,license_sha=PINS[lang]
    files=[]
    for name in [PATHS[lang],*WRAPPERS[lang],"LICENSE"]:
        data=(root/lang/name).read_bytes()
        kind="license_evidence" if name=="LICENSE" else "dependency_manifest" if name in ("go.mod","Cargo.toml") else "source"
        rel=("licenses/" if kind=="license_evidence" else "source/")+name
        write(folder/rel,data)
        files.append({"source_path":name,"capsule_path":rel,"file_kind":kind,"size_bytes":len(data),"sha256":digest(data)})
    manifest={"schema_version":1,"capsule_id":"reviewed-"+lang+"-"+digest(json.dumps(files,sort_keys=True).encode()),"capability_id":"upstream-"+lang,
              "description":"Reviewed upstream function with explicit process bridge","created_at_unix":0,
              "source_repository_url":"https://github.com/"+repo,"source_commit_sha":ref,"source_tree_sha":None,
              "dependency_closure_strategy":"pinned file plus reviewed generated bridge","files":files,
              "included_source_files":[f["source_path"] for f in files if f["file_kind"]=="source"],
              "included_symbol_ids":[],"external_or_unresolved_imports":[],"unfollowed_symbol_references":[],
              "license_evidence_files":["LICENSE"],"license_review_required":True,
              "boundary_warnings":["Wrappers are reviewed local derived code, not upstream commit bytes.",f"Upstream source blob {sha}; license blob {license_sha}"]}
    dump(folder/"manifest.json",manifest)
    return str(folder)
def run(cmd,data=None,cwd=None,timeout=90):
    r=subprocess.run(cmd,input=None if data is None else json.dumps(data),text=True,cwd=cwd,capture_output=True,timeout=timeout,check=False)
    if r.returncode: raise RuntimeError(str(cmd)+chr(10)+r.stderr+chr(10)+r.stdout)
    return json.loads(r.stdout) if data is not None else r.stdout
def native(root,generator):
    verify_sources(root)
    cpp=root/"cpp"
    draft=run([generator],SCHEMA)
    for name,key in [("composer_abi.h","header"),("composer_abi.cpp","cpp"),("client.py","python")]:
        write(cpp/name,draft[key])
    write(cpp/"native.py","import ctypes,json,sys,pathlib\nfrom client import invoke\np=pathlib.Path(__file__).resolve().parent\nprint(json.dumps({'result':invoke(ctypes.CDLL(str(p/'libcomposer.so')),*json.load(sys.stdin)['args'])},allow_nan=False))\n")
    run(["rustc","--edition=2021","src/main.rs","-o","stage"],cwd=root/"rust")
    run(["go","build","-o","stage","."],cwd=root/"go")
    run(["g++","-std=c++17","-shared","-fPIC","composer_abi.cpp","bridge.cpp","-o","libcomposer.so"],cwd=cpp)
    commands=[[str(root/"rust/stage")],["python3",str(root/"python/main.py")],[str(root/"go/stage")],
              ["python3",str(cpp/"native.py")],["node","--experimental-strip-types",str(root/"typescript/main.ts")]]
    passed=0
    for case in CASES:
        value=case[0]
        for lang,cmd,expected in zip(ORDER,commands,case[1:]):
            value=run(cmd,value)
            if value!=expected:
                raise AssertionError((lang,value,expected))
            passed+=1
        print("PIPELINE PASS",case[0],value,flush=True)
    print(json.dumps({"stage_checks_passed":passed,"pipeline_cases_passed":len(CASES),"languages":ORDER,
                      "compiled_rust_abi_generator":True,"composer_publication_gate":False}),flush=True)
def live(root,binary,probe=False):
    verify_sources(root)
    images={}
    for lang,key in IMAGE_ENV.items():
        v=("sha256:"+"0"*64) if probe else os.environ.get(key,"")
        if len(v)!=71 or not v.startswith("sha256:") or any(c not in "0123456789abcdef" for c in v[7:]):
            raise ValueError("missing immutable runtime image: "+key)
        images[lang]=v
    capsules={lang:capsule(root,lang) for lang in ORDER}
    target=root/"target"
    target.mkdir()
    write(target/"README.md","original target\n")
    def cases(i):
        return [{"input":case[i],"expected_output":case[i+1]} for case in CASES]
    components=[{"capsule_root":capsules[lang],"language":LANGS[lang],"entrypoint":ENTRY[lang],
                 "runtime_image_id":images[lang],"contract_cases":cases(i)} for i,lang in enumerate(ORDER) if lang!="cpp"]
    options={"components":components,"pipeline_cases":[{"input":c[0],"expected_output":c[-1]} for c in CASES],
             "target_root":str(target),"output_root":str(root/"published"),"license_reviewed":True}
    stage={"after_component":2,"capsule_root":capsules["cpp"],"signature":SCHEMA,"translation_units":["bridge.cpp"],
           "runtime_image_id":images["cpp"],"contract_cases":cases(3)}
    dump(root/"spec.json",options);dump(root/"stage.json",stage)
    command=[binary,"--spec",str(root/"spec.json"),"--stage",str(root/"stage.json")]
    if probe:
        r=subprocess.run(command,capture_output=True,text=True,timeout=30)
        assert r.returncode!=0 and not (root/"published").exists()
        assert "Docker CLI unavailable" in r.stderr or "immutable runtime image is not available locally" in r.stderr,r.stderr
        print("COMPOSER GATE PROBE PASS: deliberately absent image refused without publication")
        print(r.stderr.strip())
        return
    evidence=json.loads(run(command,timeout=600))
    assert evidence["payload"]["pipeline_cases_passed"]==len(CASES)
    assert len(evidence["payload"]["components"])==5
    assert (target/"README.md").read_text()=="original target\n"
    assert (root/"published").is_dir()
    dump(root/"engine-evidence.json",evidence)
    # A deliberately wrong end-to-end assertion must refuse publication.
    options["output_root"]=str(root/"rejected")
    options["pipeline_cases"][0]["expected_output"]={"value":999,"index":None}
    dump(root/"rejected-spec.json",options)
    r=subprocess.run([binary,"--spec",str(root/"rejected-spec.json"),"--stage",str(root/"stage.json")],capture_output=True,text=True,timeout=300)
    assert r.returncode!=0 and not (root/"rejected").exists()
    print("COMPOSER LIVE PIPELINE PASS; WRONG EXPECTATION REFUSED",flush=True)
def main():
    p=argparse.ArgumentParser()
    p.add_argument("mode",choices=["acquire","native","live","probe"])
    p.add_argument("root",type=Path)
    p.add_argument("--binary")
    a=p.parse_args();root=a.root.resolve()
    if a.mode=="acquire":
        acquire(root)
    else:
        if not a.binary: p.error("--binary is required")
        if a.mode=="native": native(root,a.binary)
        else: live(root,a.binary,probe=a.mode=="probe")
if __name__=="__main__":
    main()
