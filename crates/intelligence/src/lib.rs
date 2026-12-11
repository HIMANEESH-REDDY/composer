//! Source analysis, dependency graph construction, feature boundaries, and capsules.
//!
//! Tree-sitter provides syntax structure. Cross-file import and symbol resolution
//! are evidence-backed heuristics, not compiler-grade semantic guarantees.

mod analyzer;
mod boundary;
mod capsule;
mod language;
mod model;
mod parser;

pub use analyzer::{AnalysisError, analyze_repository};
pub use boundary::{
    BoundaryError, FeatureBoundary, FeatureCandidate, analyze_feature_boundary,
    recommend_feature_seeds,
};
pub use capsule::{
    CapsuleError, CapsuleFile, CapsuleManifest, CapsuleOptions, CapsuleResult,
    create_feature_capsule,
};
pub use language::SourceLanguage;
pub use model::{
    AnalysisSummary, AnalyzedFile, ImportDependency, ImportResolution, RepositoryGraph, Symbol,
    SymbolKind, SymbolReference, SymbolResolution,
};

mod callable_evidence;
pub use callable_evidence::{
    JsUnaryCallable, MultiArgumentCallable, inspect_js_commonjs_default_binding,
    inspect_js_esm_default_binding, inspect_js_unary_callables, inspect_multi_argument_callables,
};

mod static_behavior;
pub use static_behavior::{
    FunctionBehavior, MimeDataProfile, StaticBehavior, inspect_mime_data, inspect_static_behavior,
};
