//! Bind inferred interfaces to externally reviewed acceptance contracts.
use crate::{
    CompositionModel, InferredBatchSlot, compose_inferred_batch, infer_component_interfaces,
};
use composer_integration::ContractBatchOptions;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf};

/// A complete set of independently authored contracts is mandatory.
/// The model never receives contract paths, contents, or expected results.
pub fn compose_interface_batch(
    model: &dyn CompositionModel,
    requirement: &str,
    contracts: &BTreeMap<String, PathBuf>,
    options: &ContractBatchOptions,
) -> Result<Value, String> {
    if !options.license_reviewed
        || !options.reviewed_stage_candidates.is_empty()
        || !(2..=5).contains(&contracts.len())
    {
        return Err("reviewed inventory and two to five independent contracts required".into());
    }
    let (draft, slots) = reviewed_interface_slots(model, requirement, contracts)?;
    let result = compose_inferred_batch(model, &slots, options)?;
    Ok(
        json!({"interface_draft":draft,"composition":result,"scope":"independent reviewed contracts; stateless scalar Rust components"}),
    )
}

pub(crate) fn reviewed_interface_slots(
    model: &dyn CompositionModel,
    requirement: &str,
    contracts: &BTreeMap<String, PathBuf>,
) -> Result<(crate::InterfaceDraft, Vec<InferredBatchSlot>), String> {
    let draft = infer_component_interfaces(model, requirement)?;
    if draft.components.len() != contracts.len() {
        return Err("inferred interfaces do not cover exactly the independent contract set".into());
    }
    let mut slots = Vec::new();
    for (component, signature) in draft.components.iter().zip(&draft.signatures) {
        let contract = contracts.get(&component.name).ok_or_else(|| {
            format!(
                "no independent contract for inferred component {}",
                component.name
            )
        })?;
        slots.push(InferredBatchSlot {
            requirement: format!(
                "Provide exactly one reusable Rust function {}. {}",
                component.name, component.purpose
            ),
            target_alias: component.name.clone(),
            target_signature: signature.clone(),
            contract_test: contract.clone(),
            api_kind: "scalar".into(),
            disable_default_features: false,
        });
    }
    Ok((draft, slots))
}
