use std::collections::HashSet;

use common::conformance_testing::message_structure::{ScenarioId, is_multiplex_selector_ai};
use common::profile::validation::{Validated, ValidationError, ValidationErrors};
use common::profile::values::{EngineeringF64, TransmissionI32};
use common::profile::{
    AiPoint, AnalogInputs, AnalogOutputs, BinaryInputs, BinaryOutputs, PicsProfile, ProfileIndex,
};
use rand::Rng;
use tracing::{debug, info};

/// Transform a `PicsProfile` for the given scenario.
///
/// Each scenario requires a different profile to send to the outstation:
/// - `Configuration` / `Functional` / `FunctionalRepeat`: return the profile unchanged.
/// - `ModifyPoints`: randomize every AI point value within its `[minimum, maximum]` range.
/// - `Unsupported`: return a profile containing only the points present in `full_profile` but
///   absent from the submitted profile.
/// - `LowerBounds`: set every AI point value to `minimum - 1`.
/// - `UpperBounds`: set every AI point value to `maximum + 1`.
/// - `MaxCurves`: append a clone of the last curve in the profile.
/// - `MaxSchedules`: append a clone of each last schedule (BC and IEEE).
///
/// `full_profile` is the reference profile containing all possible points (loaded from
/// `profiles/full.json`). It is only used by the `Unsupported` scenario.
pub fn update_profile(
    scenario_id: &ScenarioId,
    profile: Validated<PicsProfile>,
    full_profile: &Validated<PicsProfile>,
) -> Result<Validated<PicsProfile>, ValidationErrors> {
    // Unvalidated since some scenarios produce invalid profiles.
    match scenario_id {
        ScenarioId::Configuration | ScenarioId::Functional | ScenarioId::FunctionalRepeat => {
            Ok(profile)
        }

        ScenarioId::ModifyPoints => modify_points(profile),
        ScenarioId::Unsupported => generate_unsupported_profile(profile, full_profile),
        ScenarioId::BelowLowerBounds => set_ai_out_of_bounds(profile, BoundsDirection::Lower),
        ScenarioId::AboveUpperBounds => set_ai_out_of_bounds(profile, BoundsDirection::Upper),
        ScenarioId::MaxCurves => append_clone_of_last_curve(profile),
        ScenarioId::MaxSchedules => append_clones_of_last_schedules(profile),
    }
}

/// If any selected scenario requires boundary headroom (e.g. BelowLowerBounds, AboveUpperBounds),
/// adjusts AO and AI points in the base profile that are pinned to `i32::MIN` or `i32::MAX`
/// so that extended out-of-bounds values can be represented and tested within 32-bit DNP3 transmission limits.
/// If no boundary scenarios are selected, returns the profile unmodified.
pub fn prepare_base_profile_for_scenarios(
    profile: Validated<PicsProfile>,
    scenario_ids: &[String],
) -> Result<Validated<PicsProfile>, ValidationErrors> {
    let requires_headroom = scenario_ids.iter().any(|id| {
        id.parse::<ScenarioId>()
            .map(|s| s.requires_boundary_headroom())
            .unwrap_or(false)
    });

    if !requires_headroom {
        debug!("No boundary scenarios selected; preserving base profile unmodified.");
        return Ok(profile);
    }

    info!(
        "Boundary scenario selected; adjusting base profile bounds to provide headroom for testing."
    );
    let profile_index = ProfileIndex::from_profile(&profile);
    let mut unvalidated = profile.into_unvalidated();

    // Adjust AO points
    for ao in unvalidated.ao.all_ao_points_mut() {
        let mut min = ao.minimum();
        let mut max = ao.maximum();
        let mut changed = false;
        if min == TransmissionI32(i32::MIN) {
            min = TransmissionI32(i32::MIN + 1);
            changed = true;
        }
        if max == TransmissionI32(i32::MAX) {
            max = TransmissionI32(i32::MAX - 1);
            changed = true;
        }
        if changed {
            ao.set_transmission_bounds(min, max)?;
        }
    }

    // Adjust AO-paired base and equipment AI points (leaving read-only AI bounds untouched).
    let ai_points: Vec<AiPoint> = unvalidated
        .ai
        .all_ai_points_full()
        .into_iter()
        .filter(|ai| {
            !is_multiplex_selector_ai(ai.point_index)
                && profile_index.base_ai_indices.contains(&ai.point_index)
                && profile_index.ai_to_ao.contains_key(&ai.point_index)
        })
        .cloned()
        .collect();
    for ai in ai_points {
        let mut min = ai.minimum();
        let mut max = ai.maximum();
        let mut changed = false;
        if min == TransmissionI32(i32::MIN) {
            min = TransmissionI32(i32::MIN + 1);
            changed = true;
        }
        if max == TransmissionI32(i32::MAX) {
            max = TransmissionI32(i32::MAX - 1);
            changed = true;
        }
        if changed {
            let eng_min = EngineeringF64::from_transmitted(min, ai.multiplier(), ai.offset);
            let eng_max = EngineeringF64::from_transmitted(max, ai.multiplier(), ai.offset);
            unvalidated.set_ai_point(&ai, |point| {
                point.set_eng_bounds(eng_min, eng_max)?;
                if point.value() < eng_min {
                    point.set_value(eng_min)?;
                } else if point.value() > eng_max {
                    point.set_value(eng_max)?;
                }
                Ok(())
            })?;
        }
    }

    unvalidated.into_validated()
}

// ---------------------------------------------------------------------------
// ModifyPoints
// ---------------------------------------------------------------------------
/// Set each writable (AO-paired) AI point to a random value within the intersection
/// of its AI bounds and its paired AO bounds.
fn modify_points(
    profile: Validated<PicsProfile>,
) -> Result<Validated<PicsProfile>, ValidationErrors> {
    let mut random_number_generator = rand::thread_rng();
    let profile_index = ProfileIndex::from_profile(&profile);
    // TODO: BoPoint has no value field. To change BO and BI values, add a value
    // field to BiPoint, which is the BI readback point.
    let mut unvalidated_profile = profile.into_unvalidated();
    let mut modified_point_count = 0;
    let ai_points: Vec<AiPoint> = unvalidated_profile
        .ai
        .all_ai_points_full()
        .into_iter()
        .cloned()
        .collect();
    for point in ai_points {
        if is_multiplex_selector_ai(point.point_index) {
            debug!(
                "Skipping multiplex edit selector AI point '{}' during modify_points",
                point.full_index()
            );
            continue;
        }
        let Some(paired_ao) = profile_index
            .ai_to_ao
            .get(&point.point_index)
            .and_then(|ao_idx| profile_index.ao_points.get(ao_idx))
        else {
            continue;
        };

        let tx_min = point.minimum().max(paired_ao.minimum());
        let tx_max = point.maximum().min(paired_ao.maximum());
        if tx_min > tx_max {
            debug!(
                "Skipping AI point '{}' during modify_points: disjoint AI/AO bounds [{}, {}]",
                point.full_index(),
                tx_min,
                tx_max
            );
            continue;
        }

        // Avoid the i32::MIN DNP3 "not applicable" sentinel skipped by curve/schedule writers.
        let effective_min = if tx_min.0 == i32::MIN && tx_max.0 > i32::MIN {
            i32::MIN + 1
        } else {
            tx_min.0
        };

        match unvalidated_profile.set_ai_point(&point, |point| {
            let random_tx =
                TransmissionI32(random_number_generator.gen_range(effective_min..=tx_max.0));
            let random_engineering_value =
                EngineeringF64::from_transmitted(random_tx, point.multiplier(), point.offset);
            point.set_value(random_engineering_value)
        }) {
            Ok(_) => {
                modified_point_count += 1;
            }
            Err(errors) => {
                debug!(
                    "Cannot set a random value for AI point '{}': '{}'.",
                    point.full_index(),
                    errors
                        .errors
                        .into_iter()
                        .map(|error| error.message)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
    }
    info!(
        "Set random values for {} AI points in the profile",
        modified_point_count
    );
    unvalidated_profile.into_validated()
}

// ---------------------------------------------------------------------------
// LowerBounds / UpperBounds
// ---------------------------------------------------------------------------

enum BoundsDirection {
    Lower,
    Upper,
}

fn set_ai_out_of_bounds(
    profile: Validated<PicsProfile>,
    direction: BoundsDirection,
) -> Result<Validated<PicsProfile>, ValidationErrors> {
    let profile_index = ProfileIndex::from_profile(&profile);
    let mut unvalidated_profile = profile.into_unvalidated();
    let mut modified_point_count = 0;

    let ai_points: Vec<AiPoint> = unvalidated_profile
        .ai
        .all_ai_points_full()
        .into_iter()
        .cloned()
        .collect();

    for point in ai_points {
        if is_multiplex_selector_ai(point.point_index) {
            debug!(
                "Skipping multiplex edit selector AI point '{}' during set_ai_out_of_bounds. Corresponding AO: '{}'",
                point.full_index(),
                point
                    .assoc_ao
                    .clone()
                    .unwrap_or("(No associated AO)".to_string()),
            );
            continue;
        }
        if !profile_index.base_ai_indices.contains(&point.point_index) {
            continue;
        }
        let Some(paired_ao) = profile_index
            .ai_to_ao
            .get(&point.point_index)
            .and_then(|ao_idx| profile_index.ao_points.get(ao_idx))
        else {
            continue;
        };

        let target_tx = match direction {
            BoundsDirection::Lower => match paired_ao.minimum().0.checked_sub(1) {
                Some(v) => TransmissionI32(v),
                None => {
                    tracing::debug!(
                        "AI{}: paired AO{} minimum is i32::MIN; cannot step below lower bound.",
                        point.point_index,
                        paired_ao.point_index
                    );
                    continue;
                }
            },
            BoundsDirection::Upper => match paired_ao.maximum().0.checked_add(1) {
                Some(v) => TransmissionI32(v),
                None => {
                    tracing::debug!(
                        "AI{}: paired AO{} maximum is i32::MAX; cannot step above upper bound.",
                        point.point_index,
                        paired_ao.point_index
                    );
                    continue;
                }
            },
        };

        let new_min_tx = point.minimum().min(target_tx);
        let new_max_tx = point.maximum().max(target_tx);
        let eng_min =
            EngineeringF64::from_transmitted(new_min_tx, point.multiplier(), point.offset);
        let eng_max =
            EngineeringF64::from_transmitted(new_max_tx, point.multiplier(), point.offset);
        let target_eng =
            EngineeringF64::from_transmitted(target_tx, point.multiplier(), point.offset);

        if let Err(err) = unvalidated_profile.set_ai_point(&point, |p| {
            p.set_eng_bounds(eng_min, eng_max)?;
            p.set_value(target_eng)
        }) {
            debug!(
                "Cannot set either eng bounds or value for AI point '{}': {:?}. Associated AO: 'AO{}'",
                point.full_index(),
                err,
                paired_ao.point_index
            );
            continue;
        }

        debug!(
            "Set AI point '{}' to out-of-bounds value '{}' (tx={}) relative to AO{} [{}, {}]",
            point.full_index(),
            target_eng,
            target_tx,
            paired_ao.point_index,
            paired_ao.minimum(),
            paired_ao.maximum()
        );
        modified_point_count += 1;
    }
    let validated_profile = unvalidated_profile.into_validated()?;
    info!(
        "Set {} AI point values outside their limits in the profile",
        modified_point_count
    );
    Ok(validated_profile)
}

/// Return a profile containing only the points present in `full_profile` but
/// absent from the submitted profile.
fn generate_unsupported_profile(
    profile: Validated<PicsProfile>,
    full_profile: &Validated<PicsProfile>,
) -> Result<Validated<PicsProfile>, ValidationErrors> {
    // Build point_index sets for each base section of the submitted profile.
    let submitted_ao: HashSet<u16> = profile.ao.points.iter().map(|p| p.point_index).collect();
    let submitted_bo: HashSet<u16> = profile.bo.points.iter().map(|p| p.point_index).collect();
    let submitted_ai: HashSet<u16> = profile.ai.points.iter().map(|p| p.point_index).collect();
    let submitted_bi: HashSet<u16> = profile.bi.points.iter().map(|p| p.point_index).collect();
    let submitted_ctr: HashSet<u16> = profile.ctr.iter().map(|p| p.point_index).collect();

    // Build flat point_index sets covering ALL AI points inside submitted curves/schedules.
    // A curve/schedule is considered "present" in the submitted profile if ANY of its
    // AI point indices appear in these sets; it is "unsupported" (and included in the
    // output) only when NONE of its AI point indices appear.
    let submitted_curve_ai: HashSet<u16> = profile
        .ai
        .curves
        .iter()
        .flat_map(|c| c.iter_points())
        .map(|p| p.point_index)
        .collect();

    let submitted_sched_bc_ai: HashSet<u16> = profile
        .ai
        .schedules_bc
        .iter()
        .flat_map(|s| s.iter_points())
        .map(|p| p.point_index)
        .collect();

    let submitted_sched_ai: HashSet<u16> = profile
        .ai
        .schedules
        .iter()
        .flat_map(|s| s.iter_points())
        .map(|p| p.point_index)
        .collect();

    PicsProfile::new(
        full_profile.key.clone(),
        BinaryOutputs {
            points: full_profile
                .bo
                .points
                .iter()
                .filter(|p| !submitted_bo.contains(&p.point_index))
                .cloned()
                .collect(),
        },
        BinaryInputs {
            points: full_profile
                .bi
                .points
                .iter()
                .filter(|p| !submitted_bi.contains(&p.point_index))
                .cloned()
                .collect(),
            meters: full_profile
                .bi
                .meters
                .iter()
                .skip(profile.bi.meters.len())
                .cloned()
                .collect(),
            ders: full_profile
                .bi
                .ders
                .iter()
                .skip(profile.bi.ders.len())
                .cloned()
                .collect(),
            inverters: full_profile
                .bi
                .inverters
                .iter()
                .skip(profile.bi.inverters.len())
                .cloned()
                .collect(),
            batteries: full_profile
                .bi
                .batteries
                .iter()
                .skip(profile.bi.batteries.len())
                .cloned()
                .collect(),
        },
        AnalogOutputs {
            points: full_profile
                .ao
                .points
                .iter()
                .filter(|p| !submitted_ao.contains(&p.point_index))
                .cloned()
                .collect(),
            // Equipment sub-groups: positional — include full entries beyond what submitted has.
            meters: full_profile
                .ao
                .meters
                .iter()
                .skip(profile.ao.meters.len())
                .cloned()
                .collect(),
            inverters: full_profile
                .ao
                .inverters
                .iter()
                .skip(profile.ao.inverters.len())
                .cloned()
                .collect(),
            batteries: full_profile
                .ao
                .batteries
                .iter()
                .skip(profile.ao.batteries.len())
                .cloned()
                .collect(),
        },
        AnalogInputs {
            points: full_profile
                .ai
                .points
                .iter()
                .filter(|p| !submitted_ai.contains(&p.point_index))
                .cloned()
                .collect(),
            // Curves/schedules: include if NONE of their AI point indices appear in submitted.
            curves: full_profile
                .ai
                .curves
                .iter()
                .filter(|c| {
                    !c.iter_points()
                        .iter()
                        .any(|p| submitted_curve_ai.contains(&p.point_index))
                })
                .cloned()
                .collect(),
            schedules_bc: full_profile
                .ai
                .schedules_bc
                .iter()
                .filter(|s| {
                    !s.iter_points()
                        .iter()
                        .any(|p| submitted_sched_bc_ai.contains(&p.point_index))
                })
                .cloned()
                .collect(),
            schedules: full_profile
                .ai
                .schedules
                .iter()
                .filter(|s| {
                    !s.iter_points()
                        .iter()
                        .any(|p| submitted_sched_ai.contains(&p.point_index))
                })
                .cloned()
                .collect(),
            meters: full_profile
                .ai
                .meters
                .iter()
                .skip(profile.ai.meters.len())
                .cloned()
                .collect(),
            ders: full_profile
                .ai
                .ders
                .iter()
                .skip(profile.ai.ders.len())
                .cloned()
                .collect(),
            inverters: full_profile
                .ai
                .inverters
                .iter()
                .skip(profile.ai.inverters.len())
                .cloned()
                .collect(),
            batteries: full_profile
                .ai
                .batteries
                .iter()
                .skip(profile.ai.batteries.len())
                .cloned()
                .collect(),
        },
        full_profile
            .ctr
            .iter()
            .filter(|p| !submitted_ctr.contains(&p.point_index))
            .cloned()
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// MaxCurves / MaxSchedules
// ---------------------------------------------------------------------------

fn append_clone_of_last_curve(
    profile: Validated<PicsProfile>,
) -> Result<Validated<PicsProfile>, ValidationErrors> {
    let mut new_profile = profile.into_unvalidated();

    match new_profile.ai.curves.last().cloned() {
        Some(last_curve) => {
            new_profile.ai.curves.push(last_curve);
            Ok(new_profile.into_validated()?)
        }
        None => Err(ValidationErrors::from_error(ValidationError {
            point: "".to_string(),
            message: "MaxCurves scenario requires at least one curve in the profile".to_string(),
        })),
    }
}

fn append_clones_of_last_schedules(
    profile: Validated<PicsProfile>,
) -> Result<Validated<PicsProfile>, ValidationErrors> {
    let mut new_profile = profile.into_unvalidated();

    let has_bc = new_profile.ai.schedules_bc.last().cloned().map(|last| {
        new_profile.ai.schedules_bc.push(last);
    });
    let has_sched = new_profile.ai.schedules.last().cloned().map(|last| {
        new_profile.ai.schedules.push(last);
    });
    if has_bc.is_none() && has_sched.is_none() {
        Err(ValidationErrors::from_error(ValidationError {
            point: "".to_string(),
            message: "MaxSchedules scenario requires at least one schedule in the profile"
                .to_string(),
        }))
    } else {
        Ok(new_profile.into_validated()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_full_profile() -> Validated<PicsProfile> {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../data/profiles/full.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        PicsProfile::into_validated(
            serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display())),
        )
        .expect("failed to validate full.json profile")
    }

    #[test]
    fn test_configuration_identity() {
        let profile = load_full_profile();
        let result = update_profile(&ScenarioId::Configuration, profile.clone(), &profile).unwrap();
        assert_eq!(result, profile);
    }

    #[test]
    fn test_modify_points_changes_values() {
        let profile = load_full_profile();
        let modified =
            update_profile(&ScenarioId::ModifyPoints, profile.clone(), &profile).unwrap();

        // Every point's value should remain within its declared bounds.
        for (original_pt, modified_pt) in profile.ai.points.iter().zip(modified.ai.points.iter()) {
            let eng_val = modified_pt.value();
            assert!(
                eng_val >= original_pt.eng_minimum() && eng_val <= original_pt.eng_maximum(),
                "AI{} value {} is outside [{}, {}]",
                modified_pt.point_index,
                eng_val,
                original_pt.minimum(),
                original_pt.maximum()
            );
        }

        // At least one value with a non-degenerate range should have actually changed.
        let changed = profile
            .ai
            .points
            .iter()
            .zip(modified.ai.points.iter())
            .any(|(orig, modp)| orig.minimum() < orig.maximum() && orig.value() != modp.value());
        assert!(
            changed,
            "modify_points should change at least one AI point value"
        );
    }

    #[test]
    fn test_modify_points_changes_curve_values() {
        let profile = load_full_profile();
        if profile.ai.curves.is_empty() {
            return; // nothing to test
        }
        let modified =
            update_profile(&ScenarioId::ModifyPoints, profile.clone(), &profile).unwrap();

        // At least one curve AI point with a non-degenerate range should have changed.
        let changed =
            profile
                .ai
                .curves
                .iter()
                .zip(modified.ai.curves.iter())
                .any(|(orig_c, mod_c)| {
                    orig_c
                        .iter_points()
                        .iter()
                        .zip(mod_c.iter_points().iter())
                        .any(|(orig_pt, mod_pt)| {
                            orig_pt.minimum() < orig_pt.maximum && orig_pt.value() != mod_pt.value()
                        })
                });
        assert!(
            changed,
            "modify_points should change at least one curve AI point value"
        );
    }

    #[test]
    fn test_lower_bounds_sets_values_below_original_minimum() {
        let profile = load_full_profile();
        let modified =
            update_profile(&ScenarioId::BelowLowerBounds, profile.clone(), &profile).unwrap();
        let mut modification_count = 0;
        for (original_pt, modified_pt) in profile.ai.points.iter().zip(modified.ai.points.iter()) {
            if modified_pt.value() < original_pt.eng_minimum() {
                modification_count += 1;
            }
        }
        assert!(
            modification_count >= 100,
            "Expected to modify at least 100 AI points"
        );
    }

    #[test]
    fn test_upper_bounds_sets_values_above_original_maximum() {
        let profile = load_full_profile();
        let modified =
            update_profile(&ScenarioId::AboveUpperBounds, profile.clone(), &profile).unwrap();
        let mut modification_count = 0;
        for (original_pt, modified_pt) in profile.ai.points.iter().zip(modified.ai.points.iter()) {
            if modified_pt.value() > original_pt.eng_maximum() {
                modification_count += 1;
            }
        }
        assert!(
            modification_count >= 100,
            "Expected to modify at least 100 AI points"
        );
    }

    #[test]
    fn test_max_curves_adds_one_curve() {
        let profile = load_full_profile();
        let original_count = profile.ai.curves.len();
        if original_count > 0 {
            let modified =
                update_profile(&ScenarioId::MaxCurves, profile, &load_full_profile()).unwrap();
            assert_eq!(modified.ai.curves.len(), original_count + 1);
        }
    }

    #[test]
    fn test_max_curves_errors_when_empty() {
        let mut profile = load_full_profile().into_unvalidated();
        profile.ai.curves.clear();
        let result = update_profile(
            &ScenarioId::MaxCurves,
            profile.into_validated().unwrap(),
            &load_full_profile(),
        );
        assert!(
            result.is_err(),
            "MaxCurves should return Err when profile has no curves"
        );
    }

    #[test]
    fn test_max_schedules_adds_one_schedule() {
        let profile = load_full_profile();
        let has_bc = !profile.ai.schedules_bc.is_empty();
        let has_sched = !profile.ai.schedules.is_empty();
        if !has_bc && !has_sched {
            return; // nothing to test
        }
        let orig_bc = profile.ai.schedules_bc.len();
        let orig_sched = profile.ai.schedules.len();
        let modified =
            update_profile(&ScenarioId::MaxSchedules, profile, &load_full_profile()).unwrap();
        if has_bc {
            assert_eq!(modified.ai.schedules_bc.len(), orig_bc + 1);
        }
        if has_sched {
            assert_eq!(modified.ai.schedules.len(), orig_sched + 1);
        }
    }

    #[test]
    fn test_unsupported_returns_diff() {
        let full_profile = load_full_profile();
        let mut submitted = full_profile.clone().into_unvalidated();
        if !submitted.ao.points.is_empty() {
            let removed = submitted.ao.points.remove(0);
            let result = update_profile(
                &ScenarioId::Unsupported,
                submitted.into_validated().unwrap(),
                &full_profile,
            )
            .unwrap();
            assert!(
                result
                    .ao
                    .points
                    .iter()
                    .any(|p| p.point_index == removed.point_index),
                "Unsupported scenario should include base AO points not in submitted profile"
            );
        }
    }

    #[test]
    fn test_unsupported_accounts_for_all_point_groups() {
        let full_profile = load_full_profile();
        let empty_profile = PicsProfile::new(
            full_profile.key.clone(),
            BinaryOutputs::default(),
            BinaryInputs::default(),
            AnalogOutputs::default(),
            AnalogInputs::default(),
            vec![],
        )
        .unwrap();

        let unsupported = update_profile(
            &ScenarioId::Unsupported,
            empty_profile.clone(),
            &full_profile,
        )
        .unwrap();
        assert_eq!(
            unsupported, full_profile,
            "An empty submission should leave every point unsupported"
        );

        let unsupported = update_profile(
            &ScenarioId::Unsupported,
            full_profile.clone(),
            &full_profile,
        )
        .unwrap();
        assert_eq!(
            unsupported, empty_profile,
            "A full submission should leave no points unsupported"
        );
    }

    #[test]
    fn test_unsupported_includes_only_missing_counters() {
        let full_profile = load_full_profile();
        let mut submitted = full_profile.clone().into_unvalidated();
        assert!(!submitted.ctr.is_empty(), "fixture must include counters");
        let missing = submitted.ctr.remove(0);
        let result = update_profile(
            &ScenarioId::Unsupported,
            submitted.into_validated().unwrap(),
            &full_profile,
        )
        .unwrap();
        assert_eq!(result.ctr, vec![missing]);
    }

    #[test]
    fn test_unsupported_uses_reference_key_boundaries() {
        let full_profile = load_full_profile();
        let mut submitted = PicsProfile::new(
            full_profile.key.clone(),
            BinaryOutputs::default(),
            BinaryInputs::default(),
            AnalogOutputs::default(),
            AnalogInputs::default(),
            vec![],
        )
        .unwrap()
        .into_unvalidated();
        // AI30000 is experimental in the reference profile, but would fall
        // inside the battery range under the submitted profile's boundaries.
        submitted.key.experimental.ai.start = 31000;
        let result = update_profile(
            &ScenarioId::Unsupported,
            submitted.into_validated().unwrap(),
            &full_profile,
        )
        .unwrap();
        assert_eq!(result.key, full_profile.key);
    }

    #[test]
    fn test_unsupported_includes_missing_curves() {
        let full_profile = load_full_profile();
        if full_profile.ai.curves.is_empty() {
            return; // nothing to test
        }
        let mut submitted = full_profile.clone().into_unvalidated();
        submitted.ai.curves.clear();
        let result = update_profile(
            &ScenarioId::Unsupported,
            submitted.into_validated().unwrap(),
            &full_profile,
        )
        .unwrap();
        assert_eq!(
            result.ai.curves.len(),
            full_profile.ai.curves.len(),
            "All curves from full.json should appear in unsupported result when submitted has none"
        );
    }

    #[test]
    fn test_unsupported_excludes_present_curves() {
        let full_profile = load_full_profile();
        let submitted = full_profile.clone();
        let result = update_profile(&ScenarioId::Unsupported, submitted, &full_profile).unwrap();
        assert_eq!(
            result.ai.curves.len(),
            0,
            "No curves should appear in unsupported result when submitted matches full.json"
        );
    }

    #[test]
    fn test_unsupported_equipment_positional() {
        let full_profile = load_full_profile();
        let submitted = full_profile.clone();
        let result = update_profile(&ScenarioId::Unsupported, submitted, &full_profile).unwrap();
        assert_eq!(result.ao.meters.len(), 0);
        assert_eq!(result.bi.meters.len(), 0);
        assert_eq!(result.ai.meters.len(), 0);
    }

    #[test]
    fn test_prepare_base_profile_skips_when_no_boundary_scenarios() {
        let full_profile = load_full_profile();
        let non_boundary_scenarios = vec![
            "configuration".to_string(),
            "modify_points".to_string(),
            "functional".to_string(),
        ];
        let result =
            prepare_base_profile_for_scenarios(full_profile.clone(), &non_boundary_scenarios)
                .unwrap();
        assert_eq!(
            result.ao.all_ao_points().len(),
            full_profile.ao.all_ao_points().len()
        );
        for (orig, res) in full_profile
            .ao
            .all_ao_points()
            .iter()
            .zip(result.ao.all_ao_points().iter())
        {
            assert_eq!(orig.minimum(), res.minimum());
            assert_eq!(orig.maximum(), res.maximum());
        }
    }

    #[test]
    fn test_prepare_base_profile_adjusts_when_boundary_scenario_selected() {
        let full_profile = load_full_profile();
        let boundary_scenarios = vec!["lower_bounds".to_string()];
        let result =
            prepare_base_profile_for_scenarios(full_profile.clone(), &boundary_scenarios).unwrap();
        for ao in result.ao.all_ao_points() {
            assert_ne!(
                ao.minimum(),
                TransmissionI32(i32::MIN),
                "AO{} should not be i32::MIN after boundary preparation",
                ao.point_index
            );
            assert_ne!(
                ao.maximum(),
                TransmissionI32(i32::MAX),
                "AO{} should not be i32::MAX after boundary preparation",
                ao.point_index
            );
        }
        // Read-only AI points must keep their original bounds untouched.
        let orig_index = ProfileIndex::from_profile(&full_profile);
        let res_index = ProfileIndex::from_profile(&result);
        for (ai_idx, orig_ai) in &orig_index.ai_points {
            if orig_index.base_ai_indices.contains(ai_idx)
                && !orig_index.ai_to_ao.contains_key(ai_idx)
            {
                let res_ai = &res_index.ai_points[ai_idx];
                assert_eq!(res_ai.minimum(), orig_ai.minimum());
                assert_eq!(res_ai.maximum(), orig_ai.maximum());
            }
        }
    }

    #[test]
    fn test_modify_points_leaves_read_only_ai_unchanged_and_respects_ao_bounds() {
        let profile = load_full_profile();
        let orig_index = ProfileIndex::from_profile(&profile);
        for _ in 0..5 {
            let modified =
                update_profile(&ScenarioId::ModifyPoints, profile.clone(), &profile).unwrap();
            let mod_index = ProfileIndex::from_profile(&modified);

            for (ai_idx, orig_ai) in &orig_index.ai_points {
                let mod_ai = &mod_index.ai_points[ai_idx];
                if !orig_index.ai_to_ao.contains_key(ai_idx) {
                    assert_eq!(
                        mod_ai.value(),
                        orig_ai.value(),
                        "Read-only AI{ai_idx} must not be modified by ModifyPoints"
                    );
                } else if !is_multiplex_selector_ai(*ai_idx) {
                    let ao_idx = orig_index.ai_to_ao[ai_idx];
                    let ao = &orig_index.ao_points[&ao_idx];
                    let tx = TransmissionI32::try_from_engineering(
                        mod_ai.value(),
                        mod_ai.multiplier(),
                        mod_ai.offset,
                    )
                    .expect("valid transmission value");
                    assert!(
                        tx >= ao.minimum() && tx <= ao.maximum(),
                        "AI{ai_idx} tx={tx} is outside paired AO{ao_idx} bounds [{}, {}]",
                        ao.minimum(),
                        ao.maximum()
                    );
                }
            }
        }
    }

    #[test]
    fn test_bounds_scenarios_leave_read_only_ai_and_bounds_unchanged() {
        let base = prepare_base_profile_for_scenarios(
            load_full_profile(),
            &["lower_bounds".to_string(), "upper_bounds".to_string()],
        )
        .unwrap();
        let orig_index = ProfileIndex::from_profile(&base);

        for scenario in [ScenarioId::BelowLowerBounds, ScenarioId::AboveUpperBounds] {
            let modified = update_profile(&scenario, base.clone(), &base).unwrap();
            let mod_index = ProfileIndex::from_profile(&modified);
            let mut out_of_bounds_count = 0usize;

            for (ai_idx, orig_ai) in &orig_index.ai_points {
                let mod_ai = &mod_index.ai_points[ai_idx];
                if !orig_index.base_ai_indices.contains(ai_idx)
                    || !orig_index.ai_to_ao.contains_key(ai_idx)
                    || is_multiplex_selector_ai(*ai_idx)
                {
                    assert_eq!(
                        mod_ai.value(),
                        orig_ai.value(),
                        "{scenario}: non-eligible AI{ai_idx} value must not change"
                    );
                    assert_eq!(
                        mod_ai.minimum(),
                        orig_ai.minimum(),
                        "{scenario}: non-eligible AI{ai_idx} minimum must not change"
                    );
                    assert_eq!(
                        mod_ai.maximum(),
                        orig_ai.maximum(),
                        "{scenario}: non-eligible AI{ai_idx} maximum must not change"
                    );
                } else if mod_ai.value() != orig_ai.value() {
                    let ao_idx = orig_index.ai_to_ao[ai_idx];
                    let ao = &orig_index.ao_points[&ao_idx];
                    let tx = TransmissionI32::try_from_engineering(
                        mod_ai.value(),
                        mod_ai.multiplier(),
                        mod_ai.offset,
                    )
                    .expect("valid transmission value");
                    match scenario {
                        ScenarioId::BelowLowerBounds => {
                            assert_eq!(
                                tx,
                                TransmissionI32(ao.minimum().0 - 1),
                                "AI{ai_idx} (paired with AO{ao_idx}) should be 1 LSB below AO min"
                            );
                        }
                        ScenarioId::AboveUpperBounds => {
                            assert_eq!(
                                tx,
                                TransmissionI32(ao.maximum().0 + 1),
                                "AI{ai_idx} (paired with AO{ao_idx}) should be 1 LSB above AO max"
                            );
                        }
                        _ => unreachable!(),
                    }
                    out_of_bounds_count += 1;
                }
            }
            assert!(
                out_of_bounds_count > 300,
                "{scenario}: expected >300 AO-paired points set out of bounds, got {out_of_bounds_count}"
            );
        }
    }
}
