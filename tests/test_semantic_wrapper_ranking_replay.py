"""Rank-only comparison on nine reviewed scalar APIs and additional domains."""
import test_semantic_ranking_replay as replay
from test_semantic_ranking_replay import S,B,C

# The exact nine-candidate pool from compiler admission acceptance.
replay.SOURCES = [(p,v,r,c,h, ["jaro","normalized_levenshtein","normalized_damerau_levenshtein","sorensen_dice"] if p=="strsim" else syms) for p,v,r,c,h,syms in replay.SOURCES]
replay.SOURCES.append(("textdistance","1.1.1","https://github.com/life4/textdistance.rs","0f92088dfc84a99a7652b3f6d7e268afd98dbaa6","aa672c55ab69f787dbc9126cc387dbe57fdd595f585e4524cf89018fa44ab819",["str::jaro","str::ratcliff_obershelp","str::yujian_bo","str::lig3","str::jaro_winkler"]))
replay.DEVELOPMENT=[(S,"Score approximate spelling matches with a bonus for a common beginning","textdistance","str::jaro_winkler")]
# Freeze descriptions before evaluating this change; earlier development case
# is not independent. Include known hard alternatives and other domains.
replay.HOLDOUT=[
 (S,"Give extra weight to the identical initial characters in two approximately matching names","textdistance","str::jaro_winkler"),
 (S,"Boost the similarity of partially matching words when they start with the same letters","textdistance","str::jaro_winkler"),
 (S,"Normalize edit distance by the longer input, allowing insertion deletion and substitution","strsim","normalized_levenshtein"),
 (S,"Use adjacent character pair overlap to compare two strings","strsim","sorensen_dice"),
 (B,"Compute the checksum formed from two running sums modulo 65521","adler2","adler32_slice"),
 (B,"Calculate a 32-bit integrity check with the polynomial used in gzip","crc32fast","hash"),
 (C,"Can this character occupy the first position of a Unicode identifier?","unicode-ident","is_xid_start"),
 (C,"Can this character occur after the first character in a Unicode identifier, including digits?","unicode-ident","is_xid_continue"),
]
if __name__=="__main__":
    replay.main()