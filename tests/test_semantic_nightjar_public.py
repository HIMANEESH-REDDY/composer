"""Opt-in pinned NightJar INT8, full offline verification on real targets.

Strict acceptance requires both correct first rank and independent full tests.
No oracle output is supplied to the ranker. Reuses the established reviewed
inventory and original target preservation checks.
"""
import os
from pathlib import Path
from test_semantic_multidomain_public import main, CASES, TARGETS
from test_semantic_helper_public import CASES_NEW
from test_semantic_nightjar_onnx_replay import verify, FILE
from test_semantic_rust_model_replay import memory_gate

ADLER_CASE = (
    "data integrity",
    "Compute the checksum formed from two running sums modulo 65521 rather than a polynomial CRC",
    "ported(&[u8])->u32",
    "adler2",
    "adler32_slice",
    'assert_eq!(ported(b""),1); assert_eq!(ported(b"123456789"),0x091e01de); assert_eq!(ported(b"Wikipedia"),0x11e60398);',
)
NIGHTJAR_CASES = [CASES[0], CASES[1], CASES[2], CASES_NEW[0], CASES_NEW[1], ADLER_CASE]

if __name__=="__main__":
    memory_gate(2)
    root=Path(os.environ["COMPOSER_RUST_MODEL"]).resolve()
    verify(root)
    os.environ["COMPOSER_SEMANTIC_MODEL"]=str(root/FILE)
    os.environ.pop("COMPOSER_SEMANTIC_RERANKER",None)
    os.environ.pop("COMPOSER_SOURCE_CONTEXT",None)
    # Six distinct semantic decisions: pair overlap, CRC32, Unicode start,
    # normalized edit similarity, Jaro, and Adler32 versus CRC32.
    main(targets=TARGETS,cases=NIGHTJAR_CASES)