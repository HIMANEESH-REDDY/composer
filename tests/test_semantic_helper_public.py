"""Experimental helper reranking: new target repositories, independent contracts."""
from test_semantic_multidomain_public import main, CASES

# Pinned published source revisions; targets new to the ranking suite.
TARGETS = [
    ("version_check", "https://github.com/SergioBenitez/version_check.git", "d77ef9f27cc336719b2d839d09ee6635dd22f758"),
    ("either", "https://github.com/rayon-rs/either.git", "1e4326df5972eb4a0ced66cb3b67fa0c5aca8493"),
]
# These query texts appeared in the prior ranking-only replay. Targets and
# independent contracts are new to that experiment. Retain a known CRC
# ranking regression rather than selecting only successful examples.
CASES_NEW = [
    ("approximate matching", "Return a similarity in the unit interval based on the fewest insertions, deletions and substitutions", "ported(&str,&str)->f64", "strsim", "normalized_levenshtein",
     'assert_eq!(ported("",""),1.0); assert_eq!(ported("abc","xyz"),0.0); assert!((ported("kitten","sitting")-4.0/7.0).abs()<1e-12); assert!((ported("abc","axc")-2.0/3.0).abs()<1e-12);'),
    ("approximate matching", "Match nearby characters while accounting for transpositions without a prefix bonus", "ported(&str,&str)->f64", "strsim", "jaro",
     'assert_eq!(ported("abc","abc"),1.0); assert_eq!(ported("abc","xyz"),0.0); assert!((ported("MARTHA","MARHTA")-0.9444444444444444).abs()<1e-12); assert!((ported("DIXON","DICKSONX")-0.7666666666666666).abs()<1e-12);'),
    CASES[1],
]

if __name__ == "__main__":
    main(targets=TARGETS,cases=CASES_NEW,helper_context=True)
