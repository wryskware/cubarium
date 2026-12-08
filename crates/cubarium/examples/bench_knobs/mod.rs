use anyhow::{Result, bail};
use cubarium_session::Prepared;
use cubarium_voxel::registry;
use cubarium_voxel_sim::{habitat, params::Params};
use serde_json::{Value, json};

/// Apply ordered overrides before constructing the sim and its sensory fields.
pub fn apply(prepared: &mut Prepared, args: &[String]) -> Result<Vec<Value>> {
    let mut changes = Vec::new();
    let mut fauna_changed = false;
    for assignment in args.iter().filter_map(|a| a.strip_prefix("set=")) {
        let (knob, old, new) = apply_one(prepared, assignment)
            .map_err(|e| anyhow::anyhow!("set={assignment}: {e}"))?;
        eprintln!("set {knob}: {old} -> {new}");
        fauna_changed |= knob.starts_with("fauna.");
        changes.push(json!({"assignment": assignment, "knob": knob, "old": old, "new": new}));
    }
    if fauna_changed {
        // prepare_loaded installs heuristic controllers from the saved config.
        habitat::reinstall_heuristics(&mut prepared.fauna);
    }
    Ok(changes)
}

fn apply_one(prepared: &mut Prepared, assignment: &str) -> Result<(String, Value, Value)> {
    let (name, value) = registry::parse_set(assignment).map_err(anyhow::Error::msg)?;
    let root = name.split('.').next().unwrap_or_default();
    let (name, old, new) = match root {
        "flora" | "fauna" => {
            let registry = if root == "flora" {
                cubarium_voxel_flora::registry()
            } else {
                cubarium_voxel_fauna::registry()
            };
            if registry.row_for(&name).is_none() {
                bail!("unknown parameter `{name}`");
            }
            if name == "flora.voxel_m" || name.starts_with("fauna.founding.")
                || name.ends_with(".founding_count")
            {
                bail!("`{name}` cannot be changed on a loaded world");
            }
            let read = |p: &Prepared| {
                let value = if root == "flora" {
                    registry.get(p.flora.config(), &name)
                } else {
                    registry.get(p.fauna.config(), &name)
                };
                // Some optional fields are omitted when their default is in effect.
                value.ok()
            };
            let old = read(prepared);
            let loaded = Params::over_loaded(
                prepared.world.config().clone(),
                prepared.flora.config(),
                prepared.fauna.config().clone(),
                &[assignment.to_string()],
            ).map_err(anyhow::Error::msg)?;
            if root == "flora" {
                prepared.flora.replace_config(loaded.flora).map_err(anyhow::Error::msg)?;
            } else {
                prepared.fauna.replace_config(loaded.params.fauna).map_err(anyhow::Error::msg)?;
            }
            let new = read(prepared);
            (name, json!(old), json!(new))
        }
        _ => {
            let path = if root == "world" { name.clone() } else { format!("world.{name}") };
            let (old, new) = prepared.world.set_loaded_knob(&path, value).map_err(anyhow::Error::msg)?;
            (name, json!(old), json!(new))
        }
    };
    Ok((name, old, new))
}
