//! Profile-driven control loop for the reference control station.
//!
//! Periodically compares AI readback values reported by the outstation against
//! the expected values in the loaded PicsProfile and issues corrective AO writes
//! once per scenario and again for any mismatches. Multiplexed structures (curves
//! and schedules) are written unconditionally each tick because checking them would
//! require manipulating the selector, which would disrupt the outstation's readback state.
//!
//! BO points are driven by their associated BI state: if a profile BI is not `true`,
//! the control loop sends a LATCH_ON to the paired BO.
//!
//! Conformance tests are run at the end of each control-loop iteration so that
//! results always reflect the latest writes and reads.  A `Notify` allows the
//! scenario orchestrator to trigger an immediate cycle after a `new_scenario`
//! command instead of waiting for the next periodic tick.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use common::conformance_testing::message_structure::is_multiplex_selector_ao;
use common::profile::ProfileIndex;
use common::profile::validation::ValidationErrors;
use common::profile::values::TransmissionI32;
use dnp3::app::control::{CommandStatus, Group12Var1, Group41Var1, OpType};
use dnp3::master::{
    AssociationHandle, Classes, CommandBuilder, CommandMode, CommandSupport, ReadRequest,
};
use tokio::sync::Notify;

use common::uids::ao_uid::AoUid;

use crate::conformance::run_conformance_tests;
use crate::state::ControlStationState;

/// Spawn the periodic profile-driven control loop as a background task.
///
/// The task runs every `interval_secs` seconds and:
/// 1. Syncs plain AO points against AI readbacks.
/// 2. Syncs BO points by sending LATCH_ON when the paired BI is not true.
/// 3. Writes all profile curves unconditionally.
/// 4. Writes all profile backward-compatible schedules unconditionally.
/// 5. Writes all profile IEEE 1815.2 schedules unconditionally.
/// 6. Runs conformance tests so results always follow a complete write cycle.
///
/// The first iteration runs immediately on startup without waiting for the interval.
/// Calling `notify.notify_one()` triggers an extra immediate iteration, which the
/// scenario orchestrator does after each `new_scenario` command.
/// The loop exits silently when the channel or association is dropped.
pub(crate) fn update_outstation_or_test_forever(
    state: Arc<ControlStationState>,
    association: AssociationHandle,
    interval_seconds: u64,
    notify: Arc<Notify>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            write_output_values_to_outstation(&state, &association).await;

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(interval_seconds)) => {
                    write_output_values_to_outstation(&state, &association).await;
                }
                _ = notify.notified() => {
                    tracing::info!("Received control loop notification; running immediate iteration");
                    state.reset_conformance_state();
                    write_output_values_to_outstation(&state, &association).await;
                    run_conformance_tests(&state);
                }
            }
        }
    })
}

/// Execute one full control-loop iteration.
async fn write_output_values_to_outstation(
    state: &ControlStationState,
    association: &AssociationHandle,
) {
    tracing::info!("Writing output values to outstation according to profile");
    write_all_ao_to_outstation(state, association).await;
    write_bo_to_outstation(state, association).await;
    write_curves_and_poll(state, association).await;
    write_schedules_bc(state, association).await;
    write_schedules(state, association).await;

    // Ensure post-write AI, BI, AnalogOutputStatus, and BinaryOutputStatus values are
    // refreshed even for profiles without curves or schedules.
    if let Err(err) = association
        .clone()
        .read(ReadRequest::class_scan(Classes::class0()))
        .await
    {
        tracing::warn!("Control loop: final class-0 readback poll failed: {err}");
    }
}

// ---------------------------------------------------------------------------
// Plain AO sync
// ---------------------------------------------------------------------------

/// Compute the expected transmission value for a plain (non-multiplexed) AO point.
///
/// Returns:
/// - `Ok(None)` if `ao_index` is not in `profile_index.ao_points`, is a multiplex
///   selector AO, or is paired with a curve/schedule AI point.
/// - `Ok(Some(tx))` from the paired base/equipment AI point's engineering value, or
///   `TransmissionI32(0)` clamped to `[ao.minimum(), ao.maximum()]` for unpaired AOs.
pub(crate) fn expected_plain_ao_value(
    ao_index: u16,
    profile_index: &ProfileIndex,
) -> Result<Option<TransmissionI32>, ValidationErrors> {
    let Some(ao_point) = profile_index.ao_points.get(&ao_index) else {
        return Ok(None);
    };
    if is_multiplex_selector_ao(ao_index) {
        return Ok(None);
    }

    let Some(ai_index) = profile_index
        .ao_to_ai
        .get(&ao_index)
        .filter(|ai_index| profile_index.ai_points.contains_key(ai_index))
    else {
        return Ok(Some(
            TransmissionI32(0).clamp(ao_point.minimum(), ao_point.maximum()),
        ));
    };

    // Skip AOs associated with curve/schedule AI points — those are
    // managed by write_curves / write_schedules_bc / write_schedules.
    if !profile_index.base_ai_indices.contains(ai_index) {
        return Ok(None);
    }

    let ai_point = &profile_index.ai_points[ai_index];
    TransmissionI32::try_from_engineering(ai_point.value(), ai_point.multiplier(), ai_point.offset)
        .map(Some)
}

/// Write base AO/AI pairs and AOs without configured AI values at least once per scenario.
/// Correct paired values whenever the current AI readback differs from the profile.
///
/// Curve and schedule AOs are intentionally skipped — they are managed by the dedicated
/// curve/schedule writers which set the mux selector before writing data points.
async fn write_all_ao_to_outstation(state: &ControlStationState, association: &AssociationHandle) {
    let profile_index = {
        let guard = state.profile_index.read().unwrap();
        Arc::clone(&guard)
    };

    let writes = {
        let latest_input_values = state.latest_transmission_values.read().unwrap();
        let sent_ao_values = state.sent_ao_values.read().unwrap();
        pending_ao_writes(&profile_index, &latest_input_values, &sent_ao_values)
    };

    for (ao_index, value) in writes {
        write_ao(state, association, ao_index, value).await;
    }
}

fn pending_ao_writes(
    profile_index: &ProfileIndex,
    latest_input_values: &HashMap<String, serde_json::Value>,
    sent_ao_values: &HashMap<u16, TransmissionI32>,
) -> Vec<(u16, TransmissionI32)> {
    profile_index
        .ao_points
        .keys()
        .filter_map(|&ao_index| {
            let expected_transmission = match expected_plain_ao_value(ao_index, profile_index) {
                Ok(Some(value)) => value,
                Ok(None) => return None,
                Err(err) => {
                    tracing::warn!(
                        "Skipping AO{ao_index} sync due to invalid engineering value: {err}"
                    );
                    return None;
                }
            };

            let paired_base_ai = profile_index
                .ao_to_ai
                .get(&ao_index)
                .copied()
                .filter(|ai_idx| {
                    profile_index.ai_points.contains_key(ai_idx)
                        && profile_index.base_ai_indices.contains(ai_idx)
                });

            let needs_write = match paired_base_ai {
                None => !sent_ao_values.contains_key(&ao_index),
                Some(ai_index) => {
                    !sent_ao_values.contains_key(&ao_index)
                        || match latest_input_values.get(&format!("analog_input:{ai_index}")) {
                            Some(current) => {
                                TransmissionI32(current["value"].as_f64().unwrap_or_else(|| {
                                    panic!(
                                        "Invalid value for analog input: AI{ai_index}: {current:?}"
                                    )
                                }) as i32)
                                    != expected_transmission
                            }
                            None => true, // not yet received — write the profile value
                        }
                }
            };

            needs_write.then_some((ao_index, expected_transmission))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// BO sync from BI state
// ---------------------------------------------------------------------------

/// Exercise each paired BO at least once per scenario, even if its BI is already `true`.
/// After a successful write, use the BI to decide whether a corrective write is needed.
async fn write_bo_to_outstation(state: &ControlStationState, association: &AssociationHandle) {
    let profile_index = {
        let guard = state.profile_index.read().unwrap();
        Arc::clone(&guard)
    };

    let bo_writes = {
        let latest = state.latest_transmission_values.read().unwrap();
        let sent_bo_values = state.sent_bo_values.read().unwrap();
        pending_bo_writes(&profile_index, &latest, &sent_bo_values)
    };

    for bo_index in bo_writes {
        write_bo(state, association, bo_index).await;
    }
}

fn pending_bo_writes(
    profile_index: &ProfileIndex,
    latest: &HashMap<String, serde_json::Value>,
    sent_bo_values: &HashMap<u16, bool>,
) -> Vec<u16> {
    profile_index
        .bo_points
        .keys()
        .filter_map(|&bo_index| {
            let paired_present_bi = profile_index
                .bo_to_bi
                .get(&bo_index)
                .copied()
                .filter(|bi_index| profile_index.bi_points.contains_key(bi_index));

            let needs_write = match paired_present_bi {
                None => !sent_bo_values.contains_key(&bo_index),
                Some(bi_index) => {
                    let is_true = latest
                        .get(&format!("binary_input:{bi_index}"))
                        .and_then(|v| v["value"].as_bool())
                        .unwrap_or(false);
                    !sent_bo_values.contains_key(&bo_index) || !is_true
                }
            };

            needs_write.then_some(bo_index)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Curve writer
// ---------------------------------------------------------------------------

/// Write all curves defined in the profile to the outstation unconditionally.
///
/// For each curve (1-based), the function:
/// 1. Writes the curve-edit-selector AO with the curve number.
/// 2. Writes each curve data point (curve_type, number_of_points, x/y units, x/y values)
///    for which the profile provides a value.
async fn write_curves_and_poll(state: &ControlStationState, association: &AssociationHandle) {
    let (profile_index, profile) = {
        let pi_guard = state.profile_index.read().unwrap();
        let p_guard = state.profile.read().unwrap();
        (Arc::clone(&pi_guard), Arc::clone(&p_guard))
    };

    let selector_ao_index = AoUid::Curve_DGSMn_InCrv as u16;
    if !profile_index.ao_points.contains_key(&selector_ao_index) {
        tracing::debug!("No curve selector AO found in profile; skipping curve writes");
        return;
    }

    for (curve_number, curve) in profile.ai.curves.iter().enumerate() {
        let curve_number = (curve_number as i16) + 1;
        let selector_ai_index = common::uids::ai_uid::AiUid::Curve_DGSMn_InCrv as u16;

        // Select the curve to edit.
        tracing::debug!(
            "Curve {curve_number}: sending selector AO{selector_ao_index} = {curve_number}; expected selector readback is AI{selector_ai_index}"
        );
        write_ao(
            state,
            association,
            selector_ao_index,
            TransmissionI32(curve_number.into()),
        )
        .await;

        // Write each data point for this curve.
        for ai_point in curve.iter_points() {
            let transmission_value = match TransmissionI32::try_from_engineering(
                ai_point.value(),
                ai_point.multiplier(),
                ai_point.offset,
            ) {
                Ok(value) => value,
                Err(err) => {
                    tracing::warn!(
                        "Skipping write of curve AI point with invalid engineering value: {:?}, error: {err}",
                        ai_point
                    );
                    continue;
                }
            };
            if transmission_value.0 == i32::MIN {
                tracing::warn!(
                    "Control loop: skipping write of curve AI point with DNP3 'not applicable' value: {:?}",
                    ai_point
                );
                continue;
            }
            if let Some(&ao_index) = profile_index.ai_to_ao.get(&ai_point.point_index) {
                tracing::debug!(
                    "Curve {curve_number}: sending profile point AI{} = {} through associated AO{ao_index}",
                    ai_point.point_index,
                    transmission_value.0
                );
                write_ao(state, association, ao_index, transmission_value).await;
            }
        }

        // Awaiting the read before advancing to the next curve ensures the response
        // arrives while the selector is still at curve_number.
        state
            .outstation_curve_database
            .write()
            .unwrap()
            .set_active_entry(curve_number as u16);

        // arrives while the selector is still at curve_number. The selector AI in the
        // response determines which local readback entry receives the curve data.
        tracing::debug!(
            "Curve {curve_number}: starting class-0 scan for selector AI{selector_ai_index} and curve point readback"
        );
        match association
            .clone()
            .read(ReadRequest::class_scan(Classes::class0()))
            .await
        {
            Ok(()) => tracing::debug!(
                "Curve {curve_number}: class-0 scan completed for curve point readback"
            ),
            Err(err) => {
                tracing::warn!(
                    "Control loop: readback poll for curve {curve_number} failed: {err}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Schedule (backward-compatible) writer
// ---------------------------------------------------------------------------

/// Write all backward-compatible schedules defined in the profile unconditionally.
async fn write_schedules_bc(state: &ControlStationState, association: &AssociationHandle) {
    let (profile_index, profile) = {
        let pi_guard = state.profile_index.read().unwrap();
        let p_guard = state.profile.read().unwrap();
        (Arc::clone(&pi_guard), Arc::clone(&p_guard))
    };

    let selector_ao_index = AoUid::BC_Scheduling_BC_FSCC_Schd as u16;
    if !profile_index.ao_points.contains_key(&selector_ao_index) {
        tracing::debug!("No schedule-BC selector AO found in profile; skipping BC schedule writes");
        return;
    }

    for (schedule_number, schedule) in profile.ai.schedules_bc.iter().enumerate() {
        let schedule_number = TransmissionI32((schedule_number + 1) as i32);

        write_ao(state, association, selector_ao_index, schedule_number).await;

        for ai_point in schedule.iter_points() {
            if let Some(&ao_index) = profile_index.ai_to_ao.get(&ai_point.point_index) {
                let transmission_value = match TransmissionI32::try_from_engineering(
                    ai_point.value(),
                    ai_point.multiplier(),
                    ai_point.offset,
                ) {
                    Ok(value) => value,
                    Err(err) => {
                        tracing::warn!(
                            "Skipping write of schedule BC AI point with invalid engineering value: {:?}, error: {err}",
                            ai_point
                        );
                        continue;
                    }
                };
                write_ao(state, association, ao_index, transmission_value).await;
            }
        }

        state
            .schedule_bc_database
            .write()
            .unwrap()
            .set_active_entry(schedule_number.0 as u16);
        if let Err(err) = association
            .clone()
            .read(ReadRequest::class_scan(Classes::class0()))
            .await
        {
            tracing::warn!(
                "Control loop: readback poll for BC schedule {schedule_number} failed: {err}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Schedule (IEEE 1815.2) writer
// ---------------------------------------------------------------------------

/// Write all IEEE 1815.2 schedules defined in the profile unconditionally.
async fn write_schedules(state: &ControlStationState, association: &AssociationHandle) {
    let (profile_index, profile) = {
        let pi_guard = state.profile_index.read().unwrap();
        let p_guard = state.profile.read().unwrap();
        (Arc::clone(&pi_guard), Arc::clone(&p_guard))
    };

    let selector_ao_index = AoUid::Scheduling_FSCC_Schd as u16;
    if !profile_index.ao_points.contains_key(&selector_ao_index) {
        tracing::debug!("No schedule selector AO found in profile; skipping schedule writes");
        return;
    }

    for (schedule_number, schedule) in profile.ai.schedules.iter().enumerate() {
        let schedule_number = (schedule_number as i16) + 1;

        write_ao(
            state,
            association,
            selector_ao_index,
            schedule_number.into(),
        )
        .await;

        for ai_point in schedule.iter_points() {
            let transmission_value = match TransmissionI32::try_from_engineering(
                ai_point.value(),
                ai_point.multiplier(),
                ai_point.offset,
            ) {
                Ok(value) => value,
                Err(err) => {
                    tracing::warn!(
                        "Skipping write of schedule AI point with invalid engineering value: {:?}, error: {err}",
                        ai_point
                    );
                    continue;
                }
            };

            if transmission_value.0 == i32::MIN {
                tracing::warn!(
                    "Control loop: skipping write of schedule AI point with DNP3 'not applicable' value: {:?}",
                    ai_point
                );
                continue;
            }

            if let Some(&ao_index) = profile_index.ai_to_ao.get(&ai_point.point_index) {
                write_ao(state, association, ao_index, transmission_value).await;
            }
        }

        state
            .schedule_database
            .write()
            .unwrap()
            .set_active_entry(schedule_number as u16);
        if let Err(err) = association
            .clone()
            .read(ReadRequest::class_scan(Classes::class0()))
            .await
        {
            tracing::warn!(
                "Control loop: readback poll for schedule {schedule_number} failed: {err}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Issue a single `Group41Var1` DirectOperate write to `ao_index` with `value`.
///
/// Records the write on success.  Non-success responses and transport errors are
/// logged as warnings but do not abort the caller.
async fn write_ao(
    state: &ControlStationState,
    association: &AssociationHandle,
    ao_index: u16,
    value: TransmissionI32,
) {
    // This must be variation 1 to support 32-bit values, e.g. AO1
    let headers = <CommandBuilder as CommandSupport<Group41Var1>>::single_header_u16(
        Group41Var1 {
            value: value.0,
            status: CommandStatus::Success,
        },
        ao_index,
    );

    match association
        .clone()
        .operate(CommandMode::DirectOperate, headers)
        .await
    {
        Ok(()) => {
            state.record_ao_write(ao_index, value);
            tracing::debug!("Control loop: wrote AO{ao_index} = {value} to the outstation");
        }
        Err(err) => {
            tracing::error!("Control loop: AO{ao_index} write of value {value} failed: {err}");
        }
    }
}

/// Issue a LATCH_ON `Group12Var1` DirectOperate command to `bo_index`.
///
/// Records the write on success. Non-success responses and transport errors are
/// logged as warnings but do not abort the caller.
async fn write_bo(state: &ControlStationState, association: &AssociationHandle, bo_index: u16) {
    let headers = <CommandBuilder as CommandSupport<Group12Var1>>::single_header_u16(
        Group12Var1::from_op_type(OpType::LatchOn),
        bo_index,
    );

    match association
        .clone()
        .operate(CommandMode::DirectOperate, headers)
        .await
    {
        Ok(()) => {
            state.record_bo_write(bo_index, true);
            tracing::debug!("Control loop: sent LATCH_ON to BO{bo_index}");
        }
        Err(err) => {
            tracing::warn!("Control loop: BO{bo_index} LATCH_ON failed: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::profile::PicsProfile;

    #[test]
    fn plain_ao_writes_include_outputs_without_configured_ai_values() {
        let profile = PicsProfile::load_full_profile();
        let index = ProfileIndex::from_profile(&profile);
        let writes = pending_ao_writes(&index, &HashMap::new(), &HashMap::new());
        for ao_index in [3, 18, 19, 20, 47, 257, 448, 2011, 2208, 3066, 3409, 20008] {
            let point = &index.ao_points[&ao_index];
            let (_, value) = writes
                .iter()
                .find(|(pending_index, _)| *pending_index == ao_index)
                .expect("AO without a configured AI must be written");
            assert!(*value >= point.minimum() && *value <= point.maximum());
        }
        assert!(!writes.iter().any(|(ao_index, _)| *ao_index == 249));
        assert!(!writes.iter().any(|(ao_index, _)| *ao_index == 244));
        assert!(!writes.iter().any(|(ao_index, _)| *ao_index == 2000));
        assert!(!writes.iter().any(|(ao_index, _)| *ao_index == 3000));

        let sent: HashMap<_, _> = writes.iter().copied().collect();
        let repeated = pending_ao_writes(&index, &HashMap::new(), &sent);
        assert!(!repeated.iter().any(|(ao_index, _)| *ao_index == 3));
        assert!(!repeated.iter().any(|(ao_index, _)| *ao_index == 257));
    }

    #[test]
    fn paired_bo_is_written_once_even_when_bi_is_already_true() {
        let profile = PicsProfile::load_full_profile();
        let index = ProfileIndex::from_profile(&profile);
        let (&bi_index, &bo_index) = index
            .bi_to_bo
            .iter()
            .find(|(bi_index, _)| index.bi_points.contains_key(*bi_index))
            .expect("the full profile has a configured BO/BI pair");
        let latest = |value| {
            HashMap::from([(
                format!("binary_input:{bi_index}"),
                serde_json::json!({ "value": value }),
            )])
        };
        let mut sent = HashMap::new();

        assert!(pending_bo_writes(&index, &latest(true), &sent).contains(&bo_index));
        sent.insert(bo_index, true);
        assert!(!pending_bo_writes(&index, &latest(true), &sent).contains(&bo_index));
        assert!(pending_bo_writes(&index, &latest(false), &sent).contains(&bo_index));
        assert!(pending_bo_writes(&index, &HashMap::new(), &sent).contains(&bo_index));
        sent.clear(); // A new scenario resets write tracking.
        assert!(pending_bo_writes(&index, &latest(true), &sent).contains(&bo_index));
    }

    #[test]
    fn bo_without_configured_bi_is_written_once_per_scenario() {
        let profile = PicsProfile::load_full_profile();
        let mut index = ProfileIndex::from_profile(&profile);
        let bo_index = 3;
        index.bo_points.retain(|idx, _| *idx == bo_index);
        index.bi_points.clear();

        let mut sent = HashMap::new();
        assert_eq!(
            pending_bo_writes(&index, &HashMap::new(), &sent),
            vec![bo_index]
        );
        sent.insert(bo_index, true);
        assert!(pending_bo_writes(&index, &HashMap::new(), &sent).is_empty());
        sent.clear();
        assert_eq!(
            pending_bo_writes(&index, &HashMap::new(), &sent),
            vec![bo_index]
        );
    }

    #[test]
    fn unpaired_ao_values_respect_nonzero_bounds() {
        let profile = PicsProfile::load_full_profile();
        let mut index = ProfileIndex::from_profile(&profile);
        index.ao_points.retain(|ao_index, _| *ao_index == 3);
        for (minimum, maximum, expected) in [(10, 20, 10), (-20, -10, -10)] {
            index
                .ao_points
                .get_mut(&3)
                .expect("AO3")
                .set_transmission_bounds(TransmissionI32(minimum), TransmissionI32(maximum))
                .expect("valid bounds");
            assert_eq!(
                pending_ao_writes(&index, &HashMap::new(), &HashMap::new()),
                vec![(3, TransmissionI32(expected))]
            );
        }
    }
}
