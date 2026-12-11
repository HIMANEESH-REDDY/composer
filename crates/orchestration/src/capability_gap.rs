#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    ReuseVerified,
    EvaluateCandidate,
    RetryDiscovery,
    ReviewRequired,
    RecoverDependency,
    InvestigateExecution,
    ContinueSearch,
    ConsiderGeneration,
}
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Evidence {
    pub verified: bool,
    pub eligible_remaining: usize,
    pub search_uncertain: bool,
    pub review_blocked: bool,
    pub dependency_blocked: bool,
    pub execution_uncertain: bool,
    pub bounded_search_complete: bool,
}
pub(crate) fn assess(e: Evidence) -> Decision {
    if e.verified {
        Decision::ReuseVerified
    } else if e.eligible_remaining > 0 {
        Decision::EvaluateCandidate
    } else if e.search_uncertain {
        Decision::RetryDiscovery
    } else if e.review_blocked {
        Decision::ReviewRequired
    } else if e.dependency_blocked {
        Decision::RecoverDependency
    } else if e.execution_uncertain {
        Decision::InvestigateExecution
    } else if e.bounded_search_complete {
        Decision::ConsiderGeneration
    } else {
        Decision::ContinueSearch
    }
}

impl Decision {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ReuseVerified => "reuse_component_preflight_verified",
            Self::EvaluateCandidate => "evaluate_reviewed_candidate",
            Self::RetryDiscovery => "resolve_discovery_uncertainty",
            Self::ReviewRequired => "source_review_required",
            Self::RecoverDependency => "inspect_reviewed_dependency_failure",
            Self::InvestigateExecution => "investigate_execution_failure",
            Self::ContinueSearch => "continue_bounded_search",
            Self::ConsiderGeneration => "consider_generation_within_search_scope",
        }
    }
}

impl Evidence {
    /// A bounded clean search is not a proof of global nonexistence.
    /// Unknown rejection reasons remain uncertain, rather than licensing a fallback.
    pub(crate) fn observe_rejection(&mut self, reason: &str, count: usize) {
        if count == 0 {
            return;
        }
        match reason {
            "no_repository_results" | "duplicate_repository" => {}
            "repository_policy"
            | "excluded_owner"
            | "license_not_allowed_or_missing"
            | "license_file_missing"
            | "release_tag_requires_independent_review" => {
                self.review_blocked = true;
            }
            _ => self.search_uncertain = true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Decision::*, Evidence, assess};

    #[test]
    fn complex_catalog_workflow_keeps_unrelated_failures_distinct() {
        let cases = [
            (
                "verified decoder",
                Evidence {
                    verified: true,
                    search_uncertain: true,
                    ..Evidence::default()
                },
                ReuseVerified,
            ),
            (
                "unavailable registry for trimming",
                Evidence {
                    search_uncertain: true,
                    bounded_search_complete: true,
                    ..Evidence::default()
                },
                RetryDiscovery,
            ),
            (
                "word-count candidate awaits exact approval",
                Evidence {
                    review_blocked: true,
                    bounded_search_complete: true,
                    ..Evidence::default()
                },
                ReviewRequired,
            ),
            (
                "formatter has an unavailable reviewed dependency",
                Evidence {
                    dependency_blocked: true,
                    bounded_search_complete: true,
                    ..Evidence::default()
                },
                RecoverDependency,
            ),
            (
                "library adapter execution failed",
                Evidence {
                    execution_uncertain: true,
                    bounded_search_complete: true,
                    ..Evidence::default()
                },
                InvestigateExecution,
            ),
            (
                "unattempted eligible candidate",
                Evidence {
                    eligible_remaining: 1,
                    bounded_search_complete: true,
                    ..Evidence::default()
                },
                EvaluateCandidate,
            ),
            (
                "unsearched custom business rule",
                Evidence::default(),
                ContinueSearch,
            ),
            (
                "cleanly exhausted bounded search for custom business rule",
                Evidence {
                    bounded_search_complete: true,
                    ..Evidence::default()
                },
                ConsiderGeneration,
            ),
        ];
        for (label, input, expected) in cases {
            assert_eq!(assess(input), expected, "{label}");
        }
    }

    #[test]
    fn no_false_generation_over_all_blocker_combinations() {
        let mut considered = 0;
        for bits in 0..128 {
            let b = |n: u32| bits & (1 << n) != 0;
            let input = Evidence {
                verified: b(0),
                eligible_remaining: usize::from(b(1)),
                search_uncertain: b(2),
                review_blocked: b(3),
                dependency_blocked: b(4),
                execution_uncertain: b(5),
                bounded_search_complete: b(6),
            };
            let decision = assess(input);
            let expected = if b(0) {
                ReuseVerified
            } else if b(1) {
                EvaluateCandidate
            } else if b(2) {
                RetryDiscovery
            } else if b(3) {
                ReviewRequired
            } else if b(4) {
                RecoverDependency
            } else if b(5) {
                InvestigateExecution
            } else if b(6) {
                ConsiderGeneration
            } else {
                ContinueSearch
            };
            assert_eq!(decision, expected, "evidence mask {bits}");
            if decision == ConsiderGeneration {
                considered += 1;
            }
        }
        assert_eq!(considered, 1);
    }

    #[test]
    fn actual_catalog_failure_replay_does_not_trigger_generation() {
        let report: serde_json::Value = serde_json::from_str(include_str!(
            "../../../docs/validation/catalog-intake-trial-01-failure-20261206.json"
        ))
        .unwrap();
        assert_eq!(report["published"], false);
        let diagnostic = &report["failed_slot_diagnostics"];
        assert_eq!(diagnostic["slot"], 1);
        let mut evidence = Evidence {
            eligible_remaining: 0,
            review_blocked: diagnostic["eligible_candidates"].as_u64().unwrap()
                > diagnostic["approved_candidates"].as_u64().unwrap(),
            search_uncertain: diagnostic["search_failures"].as_u64().unwrap() > 0
                || diagnostic["graph_protocol_rejections"].as_u64().unwrap() > 0,
            bounded_search_complete: false,
            ..Evidence::default()
        };
        for key in ["github_rejections", "pypi_rejections", "npm_rejections"] {
            for (reason, count) in diagnostic[key].as_object().unwrap() {
                evidence.observe_rejection(reason, count.as_u64().unwrap() as usize);
            }
        }
        let recovery = report["recovery_evidence"].as_array().unwrap();
        assert!(recovery.iter().any(|r| r["slot"] == 0
            && r["stage"] == "independent_component_preflight"
            && r["outcome"] == "passed"));
        assert!(recovery.iter().any(|r| r["slot"] == 1
            && r["stage"] == "materialization"
            && r["outcome"] == "rejected"));
        evidence.execution_uncertain = true;
        assert_eq!(assess(evidence), RetryDiscovery);
        assert_eq!(
            assess(Evidence {
                verified: true,
                ..evidence
            }),
            ReuseVerified
        );
    }
    #[test]
    fn unknown_rejection_is_not_treated_as_absence() {
        for reason in [
            "search_incomplete",
            "registry_metadata_unavailable",
            "protocol_not_eligible_or_unavailable",
            "future_unknown_reason",
        ] {
            let mut e = Evidence {
                bounded_search_complete: true,
                ..Evidence::default()
            };
            e.observe_rejection(reason, 1);
            assert_eq!(assess(e), RetryDiscovery);
        }
        let mut e = Evidence {
            bounded_search_complete: true,
            ..Evidence::default()
        };
        e.observe_rejection("release_tag_requires_independent_review", 1);
        assert_eq!(assess(e), ReviewRequired);
        let mut e = Evidence {
            bounded_search_complete: true,
            ..Evidence::default()
        };
        e.observe_rejection("no_repository_results", 2);
        assert_eq!(assess(e), ConsiderGeneration);
    }
}
