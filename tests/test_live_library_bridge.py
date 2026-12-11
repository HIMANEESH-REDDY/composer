"""Acquire exact reviewed blobs for the generated-adapter Docker diagnostic.

Fixtures are intentionally chosen for dependency-free scalar calls; this does
not validate autonomous search, third-party package installation or publication.
"""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.request

PINS = {
    # Historical revision compatible with the installed Python 3.13 runtime.
    # The newer 30507bbe pin failed to parse 3.14-only exception syntax.
    "python": ("TheAlgorithms/Python", "a6831c898a12e568c2e611d457dd71bd89488ce2",
        [("maths/greatest_common_divisor.py", "upstream.py", "a2174a8eb74a1ff149d776ec908e2a35f9b30f98"),
         ("LICENSE.md", "LICENSE", "3b7951527ab346eaae8bc8498a4741a8b9792c55")]),
    "javascript": ("jonschlinkert/is-number", "98e8ff1da1a89f93d1397a24d7413ed15421c139",
        [("index.js", "index.js", "27f19b757f7c1186b92c405a213bf0dd9b6cbe95"),
         ("LICENSE", "LICENSE", "9af4a67d206f24ecdbb5fdff2839041ca0bbd346")]),
    # Previously returned by real LLM-driven repository discovery.
    "wordcount": ("ycjcl868/wordcount", "841da1d0796b1b6fa8b24e029f4fd6462d944018",
        [("index.js", "index.js", "3115b49c6744ed46e132ede6d449398214c5b5bf"),
         ("LICENSE", "LICENSE", "6525171722f64f3eac73072cca8e50d323e3056f")]),
}

def main():
    with tempfile.TemporaryDirectory(prefix="composer-reviewed-bridge-") as tmp:
        root=Path(tmp)
        for lang,(repo,commit,files) in PINS.items():
            (root/lang).mkdir()
            for source,dest,expected in files:
                with urllib.request.urlopen(f"https://raw.githubusercontent.com/{repo}/{commit}/{source}",timeout=30) as response:
                    data=response.read(131073)
                assert len(data)<=131072
                assert hashlib.sha1(b"blob "+str(len(data)).encode()+b"\0"+data).hexdigest()==expected
                (root/lang/dest).write_bytes(data)
            print("PIN VERIFIED",repo,commit,flush=True)
        env=os.environ.copy()
        env["COMPOSER_LIBRARY_FIXTURE"]=str(root)
        for name,tag in [("COMPOSER_PYTHON_IMAGE_ID","python:3.13-slim"),("COMPOSER_NODE_IMAGE_ID","node:22-alpine")]:
            env[name]=subprocess.check_output(["docker","image","inspect",env.get(name,tag),"--format","{{.Id}}"],text=True).strip()
        if not env.get("COMPOSER_WORDCOUNT_IMAGE_ID"):
            raise ValueError("provisioned word-regex runtime image ID required")
        p=subprocess.run(["cargo","test","-p","composer-orchestration","--lib","live_reviewed_library_bridge","--locked","--","--ignored","--nocapture"],env=env,timeout=240)
        return p.returncode

if __name__=="__main__":
    raise SystemExit(main())
