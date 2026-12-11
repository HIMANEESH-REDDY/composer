# Isolated linguistic structure pilot (2026-12-06)

The Windows checkout has no installed spaCy, Stanza, NLTK, TextBlob English model or Transformers package suitable for this experiment. In the isolated analysis environment, existing TextBlob 0.19.0 (MIT license classifier) English POS tagging was available. The pilot uses its actual tagger plus a bounded surface-role extractor, not a trained dependency parser. No new runtime dependency, model download, production-code change or construction admission change was made.

## Measured results
24 authored clauses: 12 replay, 12 fresh. Reference fields were withheld from the tagger. Complete structural matches: 4/12 replay and 6/12 fresh (10/24 total). Actor and first predicate each 13/24; condition field 24/24 (seven explicit initial conditional clauses and 17 absent conditions); coordination 10/24. Of six action coordinations only one matched; five of eight object coordinations matched. Eleven cases abstained on coordination, three gave incorrect action/object decisions. All 185 token spans were checked against original source. These are character offsets on ASCII test inputs, not general UTF-8 validation. Raw POS tags, reference decisions, errors and parser-resource hashes are retained. Pilot exit 1; no semantic acceptance.

Examples: request and issue were tagged nouns in coordinated actions, while tracks was tagged as a verb in an object list. The baseline is therefore not suitable as the authority for automatic segmentation. The actor/predicate extractor abstains if its narrow grammatical shape is absent. Correct syntax alone cannot determine whether a statement specifies desired behavior or existing facts.

## Reproduction
In a separately reviewed environment with an existing TextBlob 0.19.0 installation:
    python tests/run_linguistic_structure_pilot.py <new-report.json>

The experiment was executed in the isolated analysis environment, not the Windows runtime. The exact script and report were transferred by verified hashes; Windows confirmed syntax compilation and independently checked report arithmetic and source token coverage. No fresh Rust workspace run was performed because production code was unchanged. Standards/spec review was performed by the implementing assistant; no independent adjudication or full dependency/security review was conducted. No actual application was constructed. Do not integrate this parser or widen scope based on these results. Compare a vetted contextual dependency parser against the unchanged cases and independently labeled examples before attempting integration.
