"""Frozen, bounded held-out application requirements and independent oracles.

No expected source package or API is supplied to the model. These fixtures
are authored by the acceptance harness, not an external blind benchmark.
"""
from test_engine_assembly import INVENTORY as BASE, candidate
import zlib

EXTRA = [
    ("adler2","2.0.1","https://github.com/oyvindln/adler2",
     "89a031a0f42eeff31c70dc598b398cbf31f1680f",
     "320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa",["adler32_slice"]),
    ("unicode-id-start","1.5.0","https://github.com/Boshen/unicode-id-start",
     "40f21b9f931a59b49a72eff3ec263028ed831d76",
     "0825d2e09dcae814a4273c1e1435979d414ede25b2ee235b1545da6682483765",["is_id_start","is_id_continue"]),
    ("unicode-bidi-mirroring","0.4.0","https://github.com/RazrFalcon/unicode-bidi-mirroring",
     "ba8e39b2a3b90d18d1dc2a1ddd1ee3a4a48fd63e",
     "5dfa6e8c60bb66d49db113e0125ee8711b7647b5579dc7f5f19c42357ed039fe",["is_mirroring"]),
]
INVENTORY = {
    "schema_version":2,
    "archive_sha256":{**BASE["archive_sha256"],**{p+"@"+v:h for p,v,r,c,h,syms in EXTRA},
                      "rustc-std-workspace-core@1.0.1":"aa9c45b374136f52f2d6311062c7146bff20fec063c3f5d46a410bd937746955"},
    "approved_sources":BASE["approved_sources"] + [
        candidate(p,v,s,r,c) for p,v,r,c,h,syms in EXTRA for s in syms
    ] + [candidate("fuzzy-string-distance","1.0.0","levenshtein_distance_ignore_ascii_case",
                  "https://github.com/Skeletonxf/fuzzy","b7b5661732b5a70bd2e445d8824a726e160b29ad")],
}
CASES = [
    {
        "id":"catalog_cleanup",
        "requirement":"Build a Rust catalog cleanup utility. Expose prefix_score taking two borrowed UTF-8 strings and returning f64 Jaro-Winkler similarity. Expose casefold_edits taking two borrowed UTF-8 strings and returning usize whole-string Levenshtein distance ignoring ASCII case.",
        "signatures":{"prefix_score":"prefix_score(&str,&str)->f64","casefold_edits":"casefold_edits(&str,&str)->usize"},
        "assertions":{
            "prefix_score":['assert_eq!(prefix_score("abc","abc"),1.0);','assert_eq!(prefix_score("abc","xyz"),0.0);','assert!((prefix_score("MARTHA","MARHTA")-0.9611111111111111).abs()<1e-12);'],
            "casefold_edits":['assert_eq!(casefold_edits("CAT","cat"),0);','assert_eq!(casefold_edits("kitten","SITTING"),3);','assert_eq!(casefold_edits("","abc"),3);'],
        },
        "outputs":{"prefix_score":{"field":"score_milli","scale":1000},"casefold_edits":{"field":"edits"}},
        "records":[({"prefix_score":["MARTHA","MARHTA"],"casefold_edits":["CAT","cat"]},{"score_milli":961,"edits":0}),
                   ({"prefix_score":["abc","xyz"],"casefold_edits":["kitten","SITTING"]},{"score_milli":0,"edits":3}),
                   ({"prefix_score":["abc","abc"],"casefold_edits":["","abc"]},{"score_milli":1000,"edits":3})],
    },
    {
        "id":"editor_character_inspection",
        "requirement":"Build a Rust text editor character inspection utility. Expose identifier_start taking a single Unicode character and returning bool for the Unicode ID_Start property. Expose mirrored_character taking a single Unicode character and returning bool for the Unicode Bidi_Mirrored property.",
        "signatures":{"identifier_start":"identifier_start(char)->bool","mirrored_character":"mirrored_character(char)->bool"},
        "assertions":{
            "identifier_start":["assert!(identifier_start('A'));","assert!(!identifier_start('9'));","assert!(!identifier_start('_'));"],
            "mirrored_character":["assert!(mirrored_character('('));","assert!(mirrored_character('<'));","assert!(!mirrored_character('A'));"],
        },
        "outputs":{"identifier_start":{"field":"starts_identifier"},"mirrored_character":{"field":"mirrored"}},
        "records":[({"identifier_start":["A"],"mirrored_character":["("]},{"starts_identifier":True,"mirrored":True}),
                   ({"identifier_start":["9"],"mirrored_character":["A"]},{"starts_identifier":False,"mirrored":False}),
                   ({"identifier_start":["_"],"mirrored_character":["<"]},{"starts_identifier":False,"mirrored":True})],
    },
    {
        "id":"record_integrity",
        "requirement":"Build a Rust record integrity utility. Expose payload_checksum taking a read-only byte slice and returning u32 Adler-32 checksum. Expose identifier_tail taking a single Unicode character and returning bool for the Unicode ID_Continue property.",
        "signatures":{"payload_checksum":"payload_checksum(&[u8])->u32","identifier_tail":"identifier_tail(char)->bool"},
        "assertions":{
            "payload_checksum":['assert_eq!(payload_checksum(b""),1);','assert_eq!(payload_checksum(b"123456789"),0x091e01de);','assert_eq!(payload_checksum(b"abc"),0x024d0127);'],
            "identifier_tail":["assert!(identifier_tail('A'));","assert!(identifier_tail('9'));","assert!(!identifier_tail('-'));"],
        },
        "outputs":{"payload_checksum":{"field":"checksum"},"identifier_tail":{"field":"valid_tail"}},
        "records":[({"payload_checksum":["123456789"],"identifier_tail":["9"]},{"checksum":zlib.adler32(b"123456789"),"valid_tail":True}),
                   ({"payload_checksum":[""],"identifier_tail":["-"]},{"checksum":1,"valid_tail":False}),
                   ({"payload_checksum":["abc"],"identifier_tail":["A"]},{"checksum":zlib.adler32(b"abc"),"valid_tail":True})],
    },
]
