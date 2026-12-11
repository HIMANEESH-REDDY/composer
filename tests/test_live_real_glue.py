"""Opt-in real-model glue acceptance; deterministic fallback is NOT a pass.
Run with COMPOSER_CLI pointing to the exact tested binary and COMPOSER_GLUE_TEST_MODEL
set to an installed Ollama model. Requires Docker and reviewed strsim archive.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

PIN = "7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f"
CASES = [("ab", "ba", 3), ("a", "a", 0), ("a", "b", 2),
         ("abcd", "badc", 5), ("", "abc", 6)]

def reference(a, b, transpositions):
    """Independent Wagner-Fischer recurrence, optionally allowing adjacent swaps."""
    d = [[0]*(len(b)+1) for _ in range(len(a)+1)]
    for i in range(len(a)+1): d[i][0] = i
    for j in range(len(b)+1): d[0][j] = j
    for i in range(1,len(a)+1):
        for j in range(1,len(b)+1):
            d[i][j] = min(d[i-1][j]+1, d[i][j-1]+1, d[i-1][j-1]+(a[i-1]!=b[j-1]))
            if transpositions and i>1 and j>1 and a[i-1]==b[j-2] and a[i-2]==b[j-1]:
                d[i][j]=min(d[i][j],d[i-2][j-2]+1)
    return d[-1][-1]

def main():
    for a,b,expected in CASES:
        assert reference(a,b,False)+reference(a,b,True)==expected
    exe=Path(os.environ['COMPOSER_CLI']).resolve(strict=True)
    model=os.environ['COMPOSER_GLUE_TEST_MODEL']
    root=Path(tempfile.mkdtemp(prefix='composer-real-glue-'))
    target=root/'target'; (target/'src').mkdir(parents=True); (target/'tests').mkdir()
    assertions=' '.join(f'assert_eq!(combined({json.dumps(a)},{json.dumps(b)}),{v});' for a,b,v in CASES)
    files={'Cargo.toml':'[package]\nname="glue_demo"\nversion="0.1.0"\nedition="2024"\n[dependencies]\nstrsim="=0.11.1"\n',
           'Cargo.lock':f'version = 4\n[[package]]\nname = "glue_demo"\nversion = "0.1.0"\ndependencies = ["strsim"]\n\n[[package]]\nname = "strsim"\nversion = "0.11.1"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "{PIN}"\n',
           'src/lib.rs':'pub use strsim::{levenshtein as distance, osa_distance as transposition_distance};\n',
           'tests/contract.rs':'use glue_demo::combined;\n#[test] fn independent_contract(){ '+assertions+' }\n'}
    for n,s in files.items(): (target/n).write_bytes(s.encode())
    context={'target':str(target),'output':str(root/'published'),'registry_cache':str(Path.home()/'.cargo/registry'),'contract_test':'tests/contract.rs','archive_pins':{'strsim@0.11.1':PIN},'license_reviewed':True,'contract':{'function':'combined','args':['str','str'],'returns':'usize','apis':[{'name':n,'args':['str','str'],'returns':'usize'} for n in ['distance','transposition_distance']]}}
    (root/'context.json').write_text(json.dumps(context),encoding='utf-8')
    print('EVIDENCE_DIR',root,'CLI_SHA256',hashlib.sha256(exe.read_bytes()).hexdigest(),flush=True)
    start=time.monotonic()
    result=subprocess.run([str(exe),'compose-glue','Return the sum of standard Levenshtein edit distance and optimal string alignment (transposition-aware) distance on the same two strings.','--provider','ollama','--model',model,'--context',str(root/'context.json')],capture_output=True,text=True,encoding='utf-8',errors='replace',timeout=600)
    (root/'stdout.json').write_text(result.stdout,encoding='utf-8'); (root/'stderr.txt').write_text(result.stderr,encoding='utf-8')
    print('EXIT',result.returncode,'SECONDS',round(time.monotonic()-start,2),flush=True)
    assert result.returncode==0,result.stderr[-2000:]
    proof=json.loads(result.stdout); print('RESULT',json.dumps({k:v for k,v in proof.items() if k!='verification'}),flush=True)
    assert proof['completed'] and proof['verification']['completed']
    assert all((target/n).read_bytes()==s.encode() for n,s in files.items())
    assert (root/'published/tests/contract.rs').read_bytes()==files['tests/contract.rs'].encode()
    assert 'independent_contract ... ok' in proof['verification']['log_tail']
    assert proof.get('strategy')!='deterministic_type_search','fallback is not model acceptance'
    print('MODEL_DIRECT_VERIFIED',True,'ORIGINAL_PRESERVED',True,flush=True)

if __name__=='__main__': main()
