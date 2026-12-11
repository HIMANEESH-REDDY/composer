//! Advisory adapter selection; does not invoke or authorize any runtime.
use clap::Parser;
use composer_integration::{
    AdapterCandidate, AdapterPolicy, FfiAdapterReview, OwnedNativeAbiSpec, ProcessAdapterReview,
    ffi_adapter_fingerprint, observe_ffi_adapter, observe_process_adapter, select_adapter,
};
use serde::Deserialize;
use std::{fs::File, io::Read, path::PathBuf};

const MAX_SPEC_BYTES: u64 = 64 * 1024;

#[derive(Parser)]
struct Args {
    /// JSON document containing candidates and optional policy.
    #[arg(long)]
    spec: PathBuf,
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum Spec {
    PolicyOnly {
        candidates: Vec<AdapterCandidate>,
        #[serde(default)]
        policy: AdapterPolicy,
    },
    FingerprintFfi {
        signature: OwnedNativeAbiSpec,
        translation_units: Vec<String>,
    },
    ObserveFfi {
        capsule: PathBuf,
        contracts: PathBuf,
        review: FfiAdapterReview,
        #[serde(default)]
        policy: AdapterPolicy,
    },
    ObserveProcess {
        capsule: PathBuf,
        contracts: PathBuf,
        review: ProcessAdapterReview,
        #[serde(default)]
        policy: AdapterPolicy,
    },
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let mut data = Vec::new();
    File::open(args.spec)?
        .take(MAX_SPEC_BYTES + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_SPEC_BYTES {
        return Err("adapter specification exceeds 64 KiB".into());
    }
    let spec: Spec = serde_json::from_slice(&data)?;
    let (plan, observation, mode) = match spec {
        Spec::PolicyOnly { candidates, policy } => (
            select_adapter(&candidates, policy)?,
            None,
            "policy_only_unchecked",
        ),
        Spec::FingerprintFfi {
            signature,
            translation_units,
        } => {
            let fingerprint = ffi_adapter_fingerprint(&signature, &translation_units)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status":"draft_fingerprint",
                    "abi_sha256":fingerprint,
                    "execution_authorized":false,
                    "integration_verified":false
                }))?
            );
            return Ok(());
        }
        Spec::ObserveFfi {
            capsule,
            contracts,
            review,
            policy,
        } => {
            let (candidate, observation) = observe_ffi_adapter(&capsule, &contracts, &review)?;
            (
                select_adapter(&[candidate], policy)?,
                Some(observation),
                "artifact_observation",
            )
        }
        Spec::ObserveProcess {
            capsule,
            contracts,
            review,
            policy,
        } => {
            let (candidate, observation) = observe_process_adapter(&capsule, &contracts, &review)?;
            (
                select_adapter(&[candidate], policy)?,
                Some(observation),
                "artifact_observation",
            )
        }
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "status": if plan.selected.is_some() {"recommended"} else {"blocked"},
            "evidence_mode": mode,
        "observation": observation,
        "execution_authorized": false,
            "integration_verified": false,
            "plan": plan
        }))?
    );
    Ok(())
}

fn main() {
    if let Err(error) = run(Args::parse()) {
        eprintln!("adapter selection failed: {error}");
        std::process::exit(2);
    }
}
