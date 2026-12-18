//! Semantic conformance tests for the reference control station.
//!
//! Each test checks that the required DNP3 points for a control mode have been interacted
//! with — specifically:
//! - **AI / BI points**: the control station has received at least one value for the point.
//! - **AO / BO points**: the control station has sent at least one write to the point.
//!
//! Results are logged via [`common::conformance_testing::logging::log_conformance_result`] and
//! captured by the [`common::conformance_testing::logging::ConformanceTrackingLayer`] that is
//! wired into the tracing subscriber in `main.rs`.

use std::{collections::HashMap, sync::Arc};

use common::conformance_testing::{
    logging::log_conformance_result,
    message_structure::{
        ConformanceCheck, ScenarioId, SunSpecComment, TestName, is_multiplex_selector_ai,
    },
};
use common::profile::validation::ValidationErrors;
use common::profile::values::TransmissionI32;
use common::profile::{
    AiPoint, AiValue, AoPoint, BiPoint, BoPoint, DatabasesConfig, PointIndex, PointValue,
};
use common::uids::ai_uid::AiUid;
use tracing::{Level, span};

use crate::control_loop::expected_plain_ao_value;
use crate::state::{ControlStationState, RangeViolation};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn active_scenario(state: &ControlStationState) -> Option<ScenarioId> {
    state.scenario_id.lock().unwrap().parse::<ScenarioId>().ok()
}

fn parse_record_i32(state: &ControlStationState, key: &str) -> Option<TransmissionI32> {
    let latest = state.latest_transmission_values.read().unwrap();
    let raw = latest.get(key)?.get("value")?.as_f64()?;
    if raw.is_finite() && raw >= i32::MIN as f64 && raw <= i32::MAX as f64 {
        Some(TransmissionI32(raw as i32))
    } else {
        None
    }
}

fn parse_record_bool(state: &ControlStationState, key: &str) -> Option<bool> {
    state
        .latest_transmission_values
        .read()
        .unwrap()
        .get(key)?
        .get("value")?
        .as_bool()
}

/// Returns `(attempted, base_min, base_max)` if the active scenario is a bounds scenario
/// and the scenario profile's target write for `ao_index` falls outside the base profile's
/// `[minimum, maximum]` bounds for `ao_index`.
fn out_of_bounds_target_for_ao(
    state: &ControlStationState,
    ao_index: u16,
) -> Option<(TransmissionI32, TransmissionI32, TransmissionI32)> {
    if !matches!(
        active_scenario(state),
        Some(ScenarioId::BelowLowerBounds | ScenarioId::AboveUpperBounds)
    ) {
        return None;
    }
    let base_ao = state.base_profile_index.ao_points.get(&ao_index)?;
    let profile_index = state.profile_index.read().unwrap();
    let attempted = expected_plain_ao_value(ao_index, &profile_index)
        .ok()
        .flatten()?;
    if attempted < base_ao.minimum() || attempted > base_ao.maximum() {
        Some((attempted, base_ao.minimum(), base_ao.maximum()))
    } else {
        None
    }
}

/// Reports whether the AI point at `uid` has been received from the outstation
/// (or omitted, in `Unsupported` mode).
fn validate_ai_received(state: &ControlStationState, uid: &AiPoint) -> SunSpecComment {
    let index = uid.point_index;
    let key = format!("analog_input:{index}");
    let received = state
        .latest_transmission_values
        .read()
        .unwrap()
        .contains_key(&key);

    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        let passed = !received;
        return SunSpecComment {
            uid: uid.iec_61850_uid.clone(),
            index: format!("AI{index}"),
            check: ConformanceCheck::ReceivedFromOutstation,
            value: if received {
                "Unexpectedly received".into()
            } else {
                "Not received".into()
            },
            message: if passed {
                format!("Unsupported AI{index} was properly omitted by the outstation")
            } else {
                format!("Unsupported AI{index} was unexpectedly reported by the outstation")
            },
            passed,
        };
    }

    SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("AI{index}"),
        check: ConformanceCheck::ReceivedFromOutstation,
        value: if received {
            "Received".into()
        } else {
            "Not received".into()
        },
        message: format!(
            "AI{index} has {} from the outstation",
            if received {
                "been received"
            } else {
                "not been received"
            }
        ),
        passed: received,
    }
}

/// Reports whether the BI point at `uid` has been received from the outstation
/// (or omitted, in `Unsupported` mode).
fn validate_bi_received(state: &ControlStationState, uid: &BiPoint) -> SunSpecComment {
    let index = uid.point_index;
    let key = format!("binary_input:{index}");
    let received = state
        .latest_transmission_values
        .read()
        .unwrap()
        .contains_key(&key);

    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        let passed = !received;
        return SunSpecComment {
            uid: uid.iec_61850_uid.clone(),
            index: format!("BI{index}"),
            check: ConformanceCheck::ReceivedFromOutstation,
            value: if received {
                "Unexpectedly received".into()
            } else {
                "Not received".into()
            },
            message: if passed {
                format!("Unsupported BI{index} was properly omitted by the outstation")
            } else {
                format!("Unsupported BI{index} was unexpectedly reported by the outstation")
            },
            passed,
        };
    }

    SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("BI{index}"),
        check: ConformanceCheck::ReceivedFromOutstation,
        value: if received {
            "Received".into()
        } else {
            "Not received".into()
        },
        message: format!(
            "BI{index} has {} from the outstation",
            if received {
                "been received"
            } else {
                "not been received"
            }
        ),
        passed: received,
    }
}

/// Reports whether the AO point at `uid` was accepted or properly rejected by the outstation.
fn validate_ao_sent(state: &ControlStationState, uid: &AoPoint) -> SunSpecComment {
    let index = uid.point_index;
    let sent = state.sent_ao_values.read().unwrap().get(&index).copied();

    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        let passed = sent.is_none();
        return SunSpecComment {
            uid: uid.iec_61850_uid.clone(),
            index: format!("AO{index}"),
            check: ConformanceCheck::WrittenToOutstation,
            value: match sent {
                Some(v) => format!("Accepted ({v})"),
                None => "Rejected".into(),
            },
            message: if passed {
                format!("Unsupported AO{index} write was properly rejected by the outstation")
            } else {
                format!("Unsupported AO{index} write was unexpectedly accepted by the outstation")
            },
            passed,
        };
    }

    if let Some((attempted, base_min, base_max)) = out_of_bounds_target_for_ao(state, index) {
        let passed = sent.is_none();
        return SunSpecComment {
            uid: uid.iec_61850_uid.clone(),
            index: format!("AO{index}"),
            check: ConformanceCheck::WrittenToOutstation,
            value: match sent {
                Some(v) => format!("Accepted ({v})"),
                None => "Rejected".into(),
            },
            message: if passed {
                format!(
                    "Out-of-bounds write ({attempted}) to AO{index} (allowed [{base_min}, {base_max}]) was properly rejected"
                )
            } else {
                format!(
                    "AO{index} unexpectedly accepted out-of-bounds write {attempted} (allowed [{base_min}, {base_max}])"
                )
            },
            passed,
        };
    }

    let passed = sent.is_some();
    SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("AO{index}"),
        check: ConformanceCheck::WrittenToOutstation,
        value: if passed {
            "Sent".into()
        } else {
            "Not sent".into()
        },
        message: format!(
            "AO{index} has {} to the outstation",
            if passed {
                "been written"
            } else {
                "not been written"
            }
        ),
        passed,
    }
}

/// Reports whether an AO-paired base/equipment AI readback matches the active scenario expectation.
///
/// Read-only AI points (no paired AO), multiplex selectors, and curve/schedule data points
/// return `None`.
fn validate_ai_value_matches(state: &ControlStationState, uid: &AiPoint) -> Option<SunSpecComment> {
    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        return None;
    }
    let index = uid.point_index;
    if is_multiplex_selector_ai(index) {
        return None;
    }

    let (ao_index, expected_result) = {
        let profile_index = state.profile_index.read().unwrap();
        if !profile_index.base_ai_indices.contains(&index) {
            return None;
        }
        let &ao_index = profile_index.ai_to_ao.get(&index)?;
        let ai_point = profile_index.ai_points.get(&index)?;
        let expected_result = TransmissionI32::try_from_engineering(
            ai_point.value(),
            ai_point.multiplier(),
            ai_point.offset,
        );
        (ao_index, expected_result)
    };

    let received_tx = parse_record_i32(state, &format!("analog_input:{index}"))?;

    if let Some((attempted, _, _)) = out_of_bounds_target_for_ao(state, ao_index) {
        let prior = state.prior_ai_values.read().unwrap().get(&index).copied();
        let passed = received_tx != attempted && prior.is_none_or(|p| received_tx == p);
        let message = if received_tx == attempted {
            format!("AI{index} readback unexpectedly updated to out-of-bounds value ({attempted})")
        } else if let Some(p) = prior {
            if received_tx == p {
                format!(
                    "AI{index} readback ({received_tx}) remained unchanged from prior value ({p}) and did not update to out-of-bounds value ({attempted})"
                )
            } else {
                format!(
                    "AI{index} readback ({received_tx}) changed from prior value ({p}) during out-of-bounds write ({attempted})"
                )
            }
        } else {
            format!(
                "AI{index} readback ({received_tx}) did not update to out-of-bounds value ({attempted})"
            )
        };
        return Some(SunSpecComment {
            uid: uid.iec_61850_uid.clone(),
            index: format!("AI{index}"),
            check: ConformanceCheck::ExpectedValue,
            value: received_tx.to_string(),
            message,
            passed,
        });
    }

    let expected_tx = match expected_result {
        Ok(val) => val,
        Err(err) => {
            return Some(SunSpecComment {
                uid: uid.iec_61850_uid.clone(),
                index: format!("AI{index}"),
                check: ConformanceCheck::ExpectedValue,
                value: received_tx.to_string(),
                message: format!("AI{index}: failed to scale expected scenario value: {err}"),
                passed: false,
            });
        }
    };

    let passed = received_tx == expected_tx;
    Some(SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("AI{index}"),
        check: ConformanceCheck::ExpectedValue,
        value: received_tx.to_string(),
        message: if passed {
            format!(
                "AI{index} readback ({received_tx}) matches expected scenario value ({expected_tx})"
            )
        } else {
            format!(
                "AI{index} readback ({received_tx}) does not match expected scenario value ({expected_tx})"
            )
        },
        passed,
    })
}

/// Reports whether a plain AO write (and optional AnalogOutputStatus readback) matches
/// the active scenario expectation.
fn validate_ao_value_matches(state: &ControlStationState, uid: &AoPoint) -> Option<SunSpecComment> {
    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        return None;
    }
    let index = uid.point_index;

    if let Some((attempted, _, _)) = out_of_bounds_target_for_ao(state, index) {
        let status_tx = parse_record_i32(state, &format!("analog_output:{index}"))?;
        let passed = status_tx != attempted;
        return Some(SunSpecComment {
            uid: uid.iec_61850_uid.clone(),
            index: format!("AO{index}"),
            check: ConformanceCheck::ExpectedValue,
            value: status_tx.to_string(),
            message: if passed {
                format!(
                    "AO{index} status ({status_tx}) did not update to out-of-bounds value ({attempted})"
                )
            } else {
                format!(
                    "AO{index} status unexpectedly updated to out-of-bounds value ({attempted})"
                )
            },
            passed,
        });
    }

    let expected = {
        let profile_index = state.profile_index.read().unwrap();
        match expected_plain_ao_value(index, &profile_index) {
            Ok(Some(v)) => v,
            Ok(None) => return None,
            Err(err) => {
                return Some(SunSpecComment {
                    uid: uid.iec_61850_uid.clone(),
                    index: format!("AO{index}"),
                    check: ConformanceCheck::ExpectedValue,
                    value: String::new(),
                    message: format!("AO{index}: failed to compute expected value: {err}"),
                    passed: false,
                });
            }
        }
    };

    let sent_val = state.sent_ao_values.read().unwrap().get(&index).copied()?;
    let status_tx = parse_record_i32(state, &format!("analog_output:{index}"));
    let sent_matches = sent_val == expected;
    let status_matches = status_tx.is_none_or(|status| status == expected);
    let passed = sent_matches && status_matches;

    let (value, message) = match (sent_matches, status_tx) {
        (true, Some(status)) if status == expected => (
            status.to_string(),
            format!(
                "AO{index} written value ({sent_val}) and status ({status}) match expected value ({expected})"
            ),
        ),
        (true, Some(status)) => (
            status.to_string(),
            format!(
                "AO{index} status readback ({status}) does not match expected value ({expected})"
            ),
        ),
        (true, None) => (
            sent_val.to_string(),
            format!("AO{index} written value ({sent_val}) matches expected value ({expected})"),
        ),
        (false, _) => (
            sent_val.to_string(),
            format!(
                "AO{index} written value ({sent_val}) does not match expected value ({expected})"
            ),
        ),
    };

    Some(SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("AO{index}"),
        check: ConformanceCheck::ExpectedValue,
        value,
        message,
        passed,
    })
}

/// Reports whether a BO write (and optional BinaryOutputStatus readback) matches `true`.
fn validate_bo_value_matches(state: &ControlStationState, uid: &BoPoint) -> Option<SunSpecComment> {
    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        return None;
    }
    let index = uid.point_index;
    if !state
        .profile_index
        .read()
        .unwrap()
        .bo_points
        .contains_key(&index)
    {
        return None;
    }

    let sent_val = state.sent_bo_values.read().unwrap().get(&index).copied()?;
    let status_val = parse_record_bool(state, &format!("binary_output:{index}"));
    let passed = sent_val && status_val.is_none_or(|status| status);

    let (value, message) = match (sent_val, status_val) {
        (true, Some(true)) => (
            "true".into(),
            format!("BO{index} written value (true) and status (true) match expected value (true)"),
        ),
        (true, Some(false)) => (
            "false".into(),
            format!("BO{index} status readback (false) does not match expected value (true)"),
        ),
        (true, None) => (
            "true".into(),
            format!("BO{index} written value (true) matches expected value (true)"),
        ),
        (false, _) => (
            "false".into(),
            format!("BO{index} written value (false) does not match expected value (true)"),
        ),
    };

    Some(SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("BO{index}"),
        check: ConformanceCheck::ExpectedValue,
        value,
        message,
        passed,
    })
}

/// Reports whether a BO-paired BI readback matches `true` (LatchOn).
///
/// Read-only BI points (no paired BO) return `None`.
fn validate_bi_value_matches(state: &ControlStationState, uid: &BiPoint) -> Option<SunSpecComment> {
    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        return None;
    }
    let index = uid.point_index;
    if !state
        .profile_index
        .read()
        .unwrap()
        .bi_to_bo
        .contains_key(&index)
    {
        return None;
    }

    let received_bool = parse_record_bool(state, &format!("binary_input:{index}"))?;
    let passed = received_bool;
    Some(SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("BI{index}"),
        check: ConformanceCheck::ExpectedValue,
        value: received_bool.to_string(),
        message: if passed {
            format!("BI{index} readback (true) matches expected value (true)")
        } else {
            format!("BI{index} readback (false) does not match expected value (true)")
        },
        passed,
    })
}

/// Reports whether an AI range violation has been recorded for `uid`.
fn validate_ai_in_range(state: &ControlStationState, uid: &AiPoint) -> Option<SunSpecComment> {
    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        return None;
    }
    let index = uid.point_index;
    if !state
        .profile_index
        .read()
        .unwrap()
        .ai_points
        .contains_key(&index)
        || !state
            .latest_transmission_values
            .read()
            .unwrap()
            .contains_key(&format!("analog_input:{index}"))
    {
        return None;
    }
    let violation = state
        .ai_range_violations
        .read()
        .unwrap()
        .get(&index)
        .copied();
    let passed = violation.is_none();
    let (value, message) = match violation {
        Some(RangeViolation { value, min, max }) => (
            value.to_string(),
            format!("AI{index} value {value} is out of the profile range [{min}, {max}]"),
        ),
        None => (
            "No violation recorded".into(),
            format!("AI{index} has no recorded range violation"),
        ),
    };
    Some(SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("AI{index}"),
        check: ConformanceCheck::WithinProfileRange,
        value,
        message,
        passed,
    })
}

/// Reports whether an AO readback range violation has been recorded for `uid`.
fn validate_ao_in_range(state: &ControlStationState, uid: &AoPoint) -> Option<SunSpecComment> {
    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        return None;
    }
    let index = uid.point_index;
    if !state
        .profile_index
        .read()
        .unwrap()
        .ao_points
        .contains_key(&index)
        || !state
            .latest_transmission_values
            .read()
            .unwrap()
            .contains_key(&format!("analog_output:{index}"))
    {
        return None;
    }
    let violation = state
        .ao_range_violations
        .read()
        .unwrap()
        .get(&index)
        .copied();
    let passed = violation.is_none();
    let (value, message) = match violation {
        Some(RangeViolation { value, min, max }) => (
            value.to_string(),
            format!("AO{index} value {value} is out of the profile range [{min}, {max}]"),
        ),
        None => (
            "No violation recorded".into(),
            format!("AO{index} has no recorded range violation"),
        ),
    };
    Some(SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("AO{index}"),
        check: ConformanceCheck::WithinProfileRange,
        value,
        message,
        passed,
    })
}

/// Reports whether the BO point at `uid` was accepted or properly rejected by the outstation.
fn validate_bo_sent(state: &ControlStationState, uid: &BoPoint) -> SunSpecComment {
    let index = uid.point_index;
    let sent = state.sent_bo_values.read().unwrap().get(&index).copied();

    if active_scenario(state) == Some(ScenarioId::Unsupported) {
        let passed = sent.is_none();
        return SunSpecComment {
            uid: uid.iec_61850_uid.clone(),
            index: format!("BO{index}"),
            check: ConformanceCheck::WrittenToOutstation,
            value: if sent.is_some() {
                "Accepted".into()
            } else {
                "Rejected".into()
            },
            message: if passed {
                format!("Unsupported BO{index} write was properly rejected by the outstation")
            } else {
                format!("Unsupported BO{index} write was unexpectedly accepted by the outstation")
            },
            passed,
        };
    }

    let passed = sent.is_some();
    SunSpecComment {
        uid: uid.iec_61850_uid.clone(),
        index: format!("BO{index}"),
        check: ConformanceCheck::WrittenToOutstation,
        value: if passed {
            "Sent".into()
        } else {
            "Not sent".into()
        },
        message: format!(
            "BO{index} has {} to the outstation",
            if passed {
                "been written"
            } else {
                "not been written"
            }
        ),
        passed,
    }
}

/// Validate curve readback state against the PICS profile.
///
/// For each curve entry N in the scenario profile:
/// - In `Unsupported` mode, passes iff no readback was received for that entry.
/// - In `MaxCurves` mode, for entries exceeding the base profile's `max_curves`,
///   passes iff no readback was received (the outstation rejected the over-limit entry).
/// - Otherwise, verifies that every expected writable curve point was received and
///   matches the profile's expected value.
fn validate_curves_from_outstation(state: &ControlStationState) -> Vec<SunSpecComment> {
    let scenario = active_scenario(state);
    let max_allowed = DatabasesConfig::from_profile(&state.base_profile).max_curves;
    let profile_guard = state.profile.read().unwrap();
    let profile = &*profile_guard;
    let profile_index = state.profile_index.read().unwrap();
    let selector_uid = AiUid::Curve_DGSMn_InCrv;
    let db = state.outstation_curve_database.read().unwrap();
    let mut comments = Vec::new();

    for (curve_idx, curve) in profile.ai.curves.iter().enumerate() {
        let entry_number = (curve_idx as u16) + 1;
        let received = db.received_values(entry_number);

        if scenario == Some(ScenarioId::Unsupported) {
            let passed = received.as_ref().is_none_or(|w| w.is_empty());
            comments.push(SunSpecComment {
                uid: format!("{selector_uid:?}"),
                index: format!("Curve {entry_number}"),
                check: ConformanceCheck::CurveReadbackMatchesProfile,
                value: if passed {
                    "Rejected".into()
                } else {
                    "Unexpected readback".into()
                },
                message: if passed {
                    format!("Unsupported Curve {entry_number} was properly omitted by outstation")
                } else {
                    format!(
                        "Unsupported Curve {entry_number} unexpectedly returned readback values"
                    )
                },
                passed,
            });
            continue;
        }

        if scenario == Some(ScenarioId::MaxCurves) && entry_number > max_allowed {
            let passed = received.as_ref().is_none_or(|w| w.is_empty());
            comments.push(SunSpecComment {
                uid: format!("{selector_uid:?}"),
                index: format!("Curve {entry_number}"),
                check: ConformanceCheck::CurveReadbackMatchesProfile,
                value: if passed {
                    "Rejected".into()
                } else {
                    "Unexpectedly accepted".into()
                },
                message: if passed {
                    format!(
                        "Curve {entry_number} exceeding max ({max_allowed}) was properly rejected"
                    )
                } else {
                    format!(
                        "Curve {entry_number} exceeding max ({max_allowed}) was unexpectedly accepted by outstation"
                    )
                },
                passed,
            });
            continue;
        }

        match received {
            None => {
                comments.push(SunSpecComment {
                    uid: format!("{selector_uid:?}"),
                    index: format!("Curve {entry_number}"),
                    check: ConformanceCheck::CurveReadbackMatchesProfile,
                    value: "No entry".into(),
                    message: format!(
                        "Curve {entry_number} has no database entry (out of max range)"
                    ),
                    passed: false,
                });
            }
            Some(written) if written.is_empty() => {
                comments.push(SunSpecComment {
                    uid: format!("{selector_uid:?}"),
                    index: format!("Curve {entry_number}"),
                    check: ConformanceCheck::CurveReadbackMatchesProfile,
                    value: "No readback".into(),
                    message: format!("Curve {entry_number}: no readback received from outstation"),
                    passed: false,
                });
            }
            Some(written) => {
                let expected_points: Result<Vec<(PointIndex, PointValue)>, ValidationErrors> =
                    curve
                        .iter_points()
                        .into_iter()
                        .filter(|pt| profile_index.ai_to_ao.contains_key(&pt.point_index))
                        .filter_map(|pt| match AiValue::try_from(pt) {
                            Ok(ai_val) if ai_val.value.0 == i32::MIN => None,
                            Ok(ai_val) => {
                                let point = PointValue::Ai(ai_val);
                                Some(Ok((point.key(), point)))
                            }
                            Err(err) => Some(Err(err)),
                        })
                        .collect();

                let expected_points = match expected_points {
                    Ok(v) => v,
                    Err(err) => {
                        comments.push(SunSpecComment {
                            uid: format!("{selector_uid:?}"),
                            index: format!("Curve {entry_number}"),
                            check: ConformanceCheck::CurveReadbackMatchesProfile,
                            value: String::new(),
                            message: format!("Curve {entry_number}: scaling error: {err}"),
                            passed: false,
                        });
                        continue;
                    }
                };

                let received_map: HashMap<PointIndex, PointValue> =
                    written.into_iter().map(|pv| (pv.key(), pv)).collect();

                for (key, expected) in expected_points {
                    match received_map.get(&key) {
                        None => {
                            comments.push(SunSpecComment {
                                uid: format!("{selector_uid:?}"),
                                index: key.to_string(),
                                check: ConformanceCheck::CurveReadbackMatchesProfile,
                                value: "Not received".into(),
                                message: format!(
                                    "Curve #{entry_number}, Point {key}: expected {expected}, but no readback was received"
                                ),
                                passed: false,
                            });
                        }
                        Some(point_value) if *point_value != expected => {
                            tracing::debug!(
                                "Curve {entry_number}: validating outstation readback {key} = {point_value}; expected profile value is {expected}"
                            );
                            comments.push(SunSpecComment {
                                uid: format!("{selector_uid:?}"),
                                index: key.to_string(),
                                check: ConformanceCheck::CurveReadbackMatchesProfile,
                                value: point_value.to_string(),
                                message: format!(
                                    "For a control station curve point, the control station wrote that value to the outstation, but the outstation read back a different value. Curve #{entry_number}, Point {key}: expected {expected}, got {point_value}"
                                ),
                                passed: false,
                            });
                        }
                        Some(point_value) => {
                            comments.push(SunSpecComment {
                                uid: format!("{selector_uid:?}"),
                                index: key.to_string(),
                                check: ConformanceCheck::CurveReadbackMatchesProfile,
                                value: point_value.to_string(),
                                message: format!(
                                    "Curve {entry_number} {key} readback matches profile value {expected}"
                                ),
                                passed: true,
                            });
                        }
                    }
                }
            }
        }
    }

    comments
}

/// Validate backward-compatible schedule readback state against the PICS profile.
fn validate_schedule_bc_readback(state: &ControlStationState) -> Vec<SunSpecComment> {
    let scenario = active_scenario(state);
    let max_allowed = DatabasesConfig::from_profile(&state.base_profile).max_schedules_bc;
    let profile_guard = state.profile.read().unwrap();
    let profile = &*profile_guard;
    let profile_index = state.profile_index.read().unwrap();

    let selector_uid = format!("{:?}", AiUid::BC_Scheduling_BC_FSCC_Schd);
    let db = state.schedule_bc_database.read().unwrap();
    let mut comments = Vec::new();

    for (sched_idx, schedule) in profile.ai.schedules_bc.iter().enumerate() {
        let entry_number = (sched_idx as u16) + 1;
        let received = db.written_values(entry_number);

        if scenario == Some(ScenarioId::Unsupported) {
            let passed = received.as_ref().is_none_or(|w| w.is_empty());
            comments.push(SunSpecComment {
                uid: selector_uid.clone(),
                index: format!("BC Schedule {entry_number}"),
                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                value: if passed {
                    "Rejected".into()
                } else {
                    "Unexpected readback".into()
                },
                message: if passed {
                    format!(
                        "Unsupported BC Schedule {entry_number} was properly omitted by outstation"
                    )
                } else {
                    format!(
                        "Unsupported BC Schedule {entry_number} unexpectedly returned readback values"
                    )
                },
                passed,
            });
            continue;
        }

        if scenario == Some(ScenarioId::MaxSchedules) && entry_number > max_allowed {
            let passed = received.as_ref().is_none_or(|w| w.is_empty());
            comments.push(SunSpecComment {
                uid: selector_uid.clone(),
                index: format!("BC Schedule {entry_number}"),
                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                value: if passed {
                    "Rejected".into()
                } else {
                    "Unexpectedly accepted".into()
                },
                message: if passed {
                    format!(
                        "BC Schedule {entry_number} exceeding max ({max_allowed}) was properly rejected"
                    )
                } else {
                    format!(
                        "BC Schedule {entry_number} exceeding max ({max_allowed}) was unexpectedly accepted by outstation"
                    )
                },
                passed,
            });
            continue;
        }

        match received {
            None => {
                comments.push(SunSpecComment {
                    uid: selector_uid.clone(),
                    index: format!("BC Schedule {entry_number}"),
                    check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                    value: "No entry".into(),
                    message: format!(
                        "BC Schedule {entry_number} has no database entry (out of max range)"
                    ),
                    passed: false,
                });
            }
            Some(written) if written.is_empty() => {
                comments.push(SunSpecComment {
                    uid: selector_uid.clone(),
                    index: format!("BC Schedule {entry_number}"),
                    check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                    value: "No readback".into(),
                    message: format!(
                        "BC Schedule {entry_number}: no readback received from outstation"
                    ),
                    passed: false,
                });
            }
            Some(written) => {
                let expected_points: Result<Vec<(PointIndex, PointValue)>, ValidationErrors> =
                    schedule
                        .iter_points()
                        .into_iter()
                        .filter(|pt| profile_index.ai_to_ao.contains_key(&pt.point_index))
                        .map(|pt| -> Result<_, ValidationErrors> {
                            let point = PointValue::Ai(AiValue::try_from(pt)?);
                            Ok((point.key(), point))
                        })
                        .collect();

                let expected_points = match expected_points {
                    Ok(v) => v,
                    Err(err) => {
                        comments.push(SunSpecComment {
                            uid: selector_uid.clone(),
                            index: format!("BC Schedule {entry_number}"),
                            check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                            value: String::new(),
                            message: format!("BC Schedule {entry_number}: scaling error: {err}"),
                            passed: false,
                        });
                        continue;
                    }
                };

                let received_map: HashMap<PointIndex, PointValue> =
                    written.into_iter().map(|pv| (pv.key(), pv)).collect();

                for (key, expected) in expected_points {
                    match received_map.get(&key) {
                        None => {
                            comments.push(SunSpecComment {
                                uid: selector_uid.clone(),
                                index: key.to_string(),
                                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                                value: "Not received".into(),
                                message: format!(
                                    "BC Schedule {entry_number} {key}: expected {expected}, but no readback was received"
                                ),
                                passed: false,
                            });
                        }
                        Some(point_value) if *point_value != expected => {
                            comments.push(SunSpecComment {
                                uid: selector_uid.clone(),
                                index: key.to_string(),
                                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                                value: point_value.to_string(),
                                message: format!(
                                    "BC Schedule {entry_number} {key} readback {point_value} does not match profile value {expected}"
                                ),
                                passed: false,
                            });
                        }
                        Some(point_value) => {
                            comments.push(SunSpecComment {
                                uid: selector_uid.clone(),
                                index: key.to_string(),
                                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                                value: point_value.to_string(),
                                message: format!(
                                    "BC Schedule {entry_number} {key} readback matches profile value {expected}"
                                ),
                                passed: true,
                            });
                        }
                    }
                }
            }
        }
    }

    comments
}

/// Validate IEEE 1815.2 schedule readback state against the PICS profile.
fn validate_schedule_readback(state: &ControlStationState) -> Vec<SunSpecComment> {
    let scenario = active_scenario(state);
    let max_allowed = DatabasesConfig::from_profile(&state.base_profile).max_schedules;
    let profile_guard = state.profile.read().unwrap();
    let profile = &*profile_guard;
    let profile_index = state.profile_index.read().unwrap();

    let selector_uid = format!("{:?}", AiUid::Scheduling_FSCC_Schd);
    let db = state.schedule_database.read().unwrap();
    let mut comments = Vec::new();

    for (sched_idx, schedule) in profile.ai.schedules.iter().enumerate() {
        let entry_number = (sched_idx as u16) + 1;
        let received = db.written_values(entry_number);

        if scenario == Some(ScenarioId::Unsupported) {
            let passed = received.as_ref().is_none_or(|w| w.is_empty());
            comments.push(SunSpecComment {
                uid: selector_uid.clone(),
                index: format!("Schedule {entry_number}"),
                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                value: if passed {
                    "Rejected".into()
                } else {
                    "Unexpected readback".into()
                },
                message: if passed {
                    format!(
                        "Unsupported Schedule {entry_number} was properly omitted by outstation"
                    )
                } else {
                    format!(
                        "Unsupported Schedule {entry_number} unexpectedly returned readback values"
                    )
                },
                passed,
            });
            continue;
        }

        if scenario == Some(ScenarioId::MaxSchedules) && entry_number > max_allowed {
            let passed = received.as_ref().is_none_or(|w| w.is_empty());
            comments.push(SunSpecComment {
                uid: selector_uid.clone(),
                index: format!("Schedule {entry_number}"),
                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                value: if passed {
                    "Rejected".into()
                } else {
                    "Unexpectedly accepted".into()
                },
                message: if passed {
                    format!(
                        "Schedule {entry_number} exceeding max ({max_allowed}) was properly rejected"
                    )
                } else {
                    format!(
                        "Schedule {entry_number} exceeding max ({max_allowed}) was unexpectedly accepted by outstation"
                    )
                },
                passed,
            });
            continue;
        }

        match received {
            None => {
                comments.push(SunSpecComment {
                    uid: selector_uid.clone(),
                    index: format!("Schedule {entry_number}"),
                    check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                    value: "No entry".into(),
                    message: format!(
                        "Schedule {entry_number} has no database entry (out of max range)"
                    ),
                    passed: false,
                });
            }
            Some(written) if written.is_empty() => {
                comments.push(SunSpecComment {
                    uid: selector_uid.clone(),
                    index: format!("Schedule {entry_number}"),
                    check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                    value: "No readback".into(),
                    message: format!(
                        "Schedule {entry_number}: no readback received from outstation"
                    ),
                    passed: false,
                });
            }
            Some(written) => {
                let expected_points: Result<Vec<(PointIndex, PointValue)>, ValidationErrors> =
                    schedule
                        .iter_points()
                        .into_iter()
                        .filter(|pt| profile_index.ai_to_ao.contains_key(&pt.point_index))
                        .filter_map(|pt| match AiValue::try_from(pt) {
                            Ok(ai_val) if ai_val.value.0 == i32::MIN => None,
                            Ok(ai_val) => {
                                let point = PointValue::Ai(ai_val);
                                Some(Ok((point.key(), point)))
                            }
                            Err(err) => Some(Err(err)),
                        })
                        .collect();

                let expected_points = match expected_points {
                    Ok(v) => v,
                    Err(err) => {
                        comments.push(SunSpecComment {
                            uid: selector_uid.clone(),
                            index: format!("Schedule {entry_number}"),
                            check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                            value: String::new(),
                            message: format!("Schedule {entry_number}: scaling error: {err}"),
                            passed: false,
                        });
                        continue;
                    }
                };

                let received_map: HashMap<PointIndex, PointValue> =
                    written.into_iter().map(|pv| (pv.key(), pv)).collect();

                for (key, expected) in expected_points {
                    match received_map.get(&key) {
                        None => {
                            comments.push(SunSpecComment {
                                uid: selector_uid.clone(),
                                index: key.to_string(),
                                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                                value: "Not received".into(),
                                message: format!(
                                    "Schedule {entry_number} {key}: expected {expected}, but no readback was received"
                                ),
                                passed: false,
                            });
                        }
                        Some(point_value) if *point_value != expected => {
                            comments.push(SunSpecComment {
                                uid: selector_uid.clone(),
                                index: key.to_string(),
                                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                                value: point_value.to_string(),
                                message: format!(
                                    "Schedule {entry_number} {key} readback {point_value} does not match profile value {expected}"
                                ),
                                passed: false,
                            });
                        }
                        Some(point_value) => {
                            comments.push(SunSpecComment {
                                uid: selector_uid.clone(),
                                index: key.to_string(),
                                check: ConformanceCheck::ScheduleReadbackMatchesProfile,
                                value: point_value.to_string(),
                                message: format!(
                                    "Schedule {entry_number} {key} readback matches profile value {expected}"
                                ),
                                passed: true,
                            });
                        }
                    }
                }
            }
        }
    }

    comments
}

fn collect_point_comments(
    state: &ControlStationState,
    ai_uids: &[AiPoint],
    bi_uids: &[BiPoint],
    ao_uids: &[AoPoint],
    bo_uids: &[BoPoint],
) -> Vec<SunSpecComment> {
    let mut comments = Vec::new();
    comments.extend(ai_uids.iter().map(|uid| validate_ai_received(state, uid)));
    comments.extend(bi_uids.iter().map(|uid| validate_bi_received(state, uid)));
    comments.extend(ao_uids.iter().map(|uid| validate_ao_sent(state, uid)));
    comments.extend(bo_uids.iter().map(|uid| validate_bo_sent(state, uid)));
    comments.extend(
        ai_uids
            .iter()
            .filter_map(|uid| validate_ai_value_matches(state, uid)),
    );
    comments.extend(
        bi_uids
            .iter()
            .filter_map(|uid| validate_bi_value_matches(state, uid)),
    );
    comments.extend(
        ao_uids
            .iter()
            .filter_map(|uid| validate_ao_value_matches(state, uid)),
    );
    comments.extend(
        bo_uids
            .iter()
            .filter_map(|uid| validate_bo_value_matches(state, uid)),
    );
    comments.extend(
        ai_uids
            .iter()
            .filter_map(|uid| validate_ai_in_range(state, uid)),
    );
    comments.extend(
        ao_uids
            .iter()
            .filter_map(|uid| validate_ao_in_range(state, uid)),
    );
    comments
}

fn run_test(
    state: &ControlStationState,
    ai_uids: &[AiPoint],
    bi_uids: &[BiPoint],
    ao_uids: &[AoPoint],
    bo_uids: &[BoPoint],
) {
    let comments = collect_point_comments(state, ai_uids, bi_uids, ao_uids, bo_uids);
    log_conformance_result(comments.iter().all(|comment| comment.passed), comments);
}

// ---------------------------------------------------------------------------
// Per-mode tests
// ---------------------------------------------------------------------------

fn mon_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::mon_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn residual(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::residual(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn alarm_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::alarm_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn conn_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::conn_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn serv_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::serv_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn op_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::op_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

/// Reference Indication Test CURVE-001
/// PDF download for reference: https://restservice.epri.com/publicdownload/000000003002016144/0/Product
fn curve_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::curve_001(&state.profile_index.read().unwrap());
    let mut comments = Vec::new();
    comments.extend(pts.bi.iter().map(|uid| validate_bi_received(state, uid)));
    comments.extend(pts.ao.iter().map(|uid| validate_ao_sent(state, uid)));
    comments.extend(validate_curves_from_outstation(state));
    log_conformance_result(comments.iter().all(|comment| comment.passed), comments);
}

fn curve_002(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::curve_002(&state.profile_index.read().unwrap());
    let mut comments = Vec::new();
    comments.extend(pts.bi.iter().map(|uid| validate_bi_received(state, uid)));
    comments.extend(pts.ao.iter().map(|uid| validate_ao_sent(state, uid)));
    comments.extend(validate_curves_from_outstation(state));
    log_conformance_result(comments.iter().all(|comment| comment.passed), comments);
}

fn curve_003(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::curve_003(&state.profile_index.read().unwrap());
    let mut comments = Vec::new();
    comments.extend(pts.bi.iter().map(|uid| validate_bi_received(state, uid)));
    comments.extend(pts.ao.iter().map(|uid| validate_ao_sent(state, uid)));
    comments.extend(validate_curves_from_outstation(state));
    log_conformance_result(comments.iter().all(|comment| comment.passed), comments);
}

fn vrt_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::vrt_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn frt_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::frt_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn fw_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::fw_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn drcs_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::drcs_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn dvw_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::dvw_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn apl_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::apl_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn chg_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::chg_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn ccm_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::ccm_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn apr1_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::apr1_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn apr2_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::apr2_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn apr3_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::apr3_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn agc_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::agc_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn aps_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::aps_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn vw_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::vw_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn fwc_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::fwc_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn cvar_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::cvar_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn fpf_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::fpf_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn vv_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::vv_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn wv_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::wv_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn pfc_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::pfc_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn psig_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::psig_001(&state.profile_index.read().unwrap());
    run_test(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
}

fn sched_001(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::sched_001(&state.profile_index.read().unwrap());
    let mut comments = collect_point_comments(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
    comments.extend(validate_schedule_bc_readback(state));
    log_conformance_result(comments.iter().all(|comment| comment.passed), comments);
}

fn sched_002(state: &ControlStationState) {
    let pts =
        common::conformance_testing::point_lists::sched_002(&state.profile_index.read().unwrap());
    let mut comments = collect_point_comments(state, &pts.ai, &pts.bi, &pts.ao, &pts.bo);
    comments.extend(validate_schedule_readback(state));
    log_conformance_result(comments.iter().all(|comment| comment.passed), comments);
}

// ---------------------------------------------------------------------------
// Top-level entry point
// ---------------------------------------------------------------------------

/// Run all conformance tests against the current control station state.
///
/// Each test is wrapped in a tracing span whose `test_name` field is captured
/// by the [`ConformanceTrackingLayer`][common::conformance_testing::logging::ConformanceTrackingLayer]
/// to associate logged events with the correct [`TestName`].
///
/// # Note on startup validity
///
/// Results are only meaningful after at least one complete integrity poll has returned.
/// Tests that check AI values will report "Not received" failures if called before
/// the outstation has responded to the first poll.
pub fn run_conformance_tests(state: &Arc<ControlStationState>) {
    tracing::info!("Running conformance tests.");
    macro_rules! run {
        ($test_name:ident, $fn:ident) => {{
            let _span =
                span!(Level::INFO, "", test_name = %TestName::$test_name).entered();
            $fn(state);
        }};
    }

    run!(MON_001, mon_001);
    run!(ALARM_001, alarm_001);
    run!(CONN_001, conn_001);
    run!(SERV_001, serv_001);
    run!(OP_001, op_001);
    run!(CURVE_001, curve_001);
    run!(CURVE_002, curve_002);
    run!(CURVE_003, curve_003);
    run!(VRT_001, vrt_001);
    run!(FRT_001, frt_001);
    run!(FW_001, fw_001);
    run!(DRCS_001, drcs_001);
    run!(DVW_001, dvw_001);
    run!(APL_001, apl_001);
    run!(CHG_001, chg_001);
    run!(CCM_001, ccm_001);
    run!(APR1_001, apr1_001);
    run!(APR2_001, apr2_001);
    run!(APR3_001, apr3_001);
    run!(AGC_001, agc_001);
    run!(APS_001, aps_001);
    run!(VW_001, vw_001);
    run!(FWC_001, fwc_001);
    run!(CVAR_001, cvar_001);
    run!(FPF_001, fpf_001);
    run!(VV_001, vv_001);
    run!(WV_001, wv_001);
    run!(PFC_001, pfc_001);
    run!(PSIG_001, psig_001);
    run!(SCHED_001, sched_001);
    run!(SCHED_002, sched_002);
    run!(RESIDUAL, residual);
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex, RwLock};

    use common::conformance_testing::message_structure::TestEvent;
    use common::profile::values::TransmissionI32;
    use common::profile::{
        CurveDatabase, DatabasesConfig, PicsProfile, ProfileIndex, ScheduleBCDatabase,
        ScheduleDatabase,
    };
    use common::uids::{ao_uid::AoUid, bi_uid::BiUid, bo_uid::BoUid};
    use tracing::{
        Event, Subscriber,
        field::{Field, Visit},
    };
    use tracing_subscriber::{Layer, layer::Context, prelude::*};

    use super::*;

    struct EventCapture(Arc<Mutex<Vec<TestEvent>>>);

    impl<S: Subscriber> Layer<S> for EventCapture {
        fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
            struct EventVisitor<'a>(&'a Mutex<Vec<TestEvent>>);

            impl Visit for EventVisitor<'_> {
                fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                    if field.name() == "event_json" {
                        self.0.lock().expect("lock captured events").push(
                            serde_json::from_str(&format!("{value:?}"))
                                .expect("parse conformance event"),
                        );
                    }
                }
            }

            event.record(&mut EventVisitor(&self.0));
        }
    }

    fn test_state() -> ControlStationState {
        let profile = Arc::new(PicsProfile::load_full_profile());
        let config = DatabasesConfig::from_profile(&profile);
        let profile_index = Arc::new(ProfileIndex::from_profile(&profile));
        ControlStationState {
            latest_transmission_values: RwLock::new(HashMap::new()),
            base_profile: Arc::clone(&profile),
            base_profile_index: Arc::clone(&profile_index),
            profile_index: RwLock::new(profile_index),
            outstation_curve_database: RwLock::new(CurveDatabase::from_profile(
                &profile,
                config.max_curves,
                AiUid::Curve_DGSMn_InCrv,
            )),
            schedule_bc_database: RwLock::new(ScheduleBCDatabase::from_profile(
                &profile,
                config.max_schedules_bc,
                AiUid::BC_Scheduling_BC_FSCC_Schd,
            )),
            schedule_database: RwLock::new(ScheduleDatabase::from_profile(
                &profile,
                config.max_schedules,
                AiUid::Scheduling_FSCC_Schd,
            )),
            profile: RwLock::new(profile),
            sent_ao_values: RwLock::new(HashMap::new()),
            sent_bo_values: RwLock::new(HashMap::new()),
            prior_ai_values: RwLock::new(HashMap::new()),
            ai_range_violations: RwLock::new(HashMap::new()),
            ao_range_violations: RwLock::new(HashMap::new()),
            scenario_id: Arc::new(Mutex::new(String::new())),
        }
    }

    #[test]
    fn mon_001_reports_only_loaded_profile_points() {
        let state = test_state();
        let profile = state.profile.read().expect("lock profile");
        let mut profile_index = ProfileIndex::from_profile(&profile);
        drop(profile);
        let removed_index = AiUid::Monitoring_DECP_EcpConnType as u16;
        let retained_index = AiUid::Monitoring_DECP_PhsConnTyp as u16;
        profile_index.ai_points.remove(&removed_index);
        profile_index
            .ai_points
            .get_mut(&retained_index)
            .expect("AI point")
            .iec_61850_uid = "loaded-profile-uid".to_owned();
        *state.profile_index.write().expect("lock profile index") = Arc::new(profile_index);

        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(EventCapture(Arc::clone(&events)));
        tracing::subscriber::with_default(subscriber, || mon_001(&state));
        let events = events.lock().expect("lock captured events");
        assert_eq!(events.len(), 1);
        assert!(
            !events[0]
                .comments
                .iter()
                .any(|comment| comment.index == format!("AI{removed_index}"))
        );
        assert!(events[0].comments.iter().any(|comment| {
            comment.index == format!("AI{retained_index}") && comment.uid == "loaded-profile-uid"
        }));
    }

    #[test]
    fn residual_runs_checks_for_uncovered_profile_points() {
        let state = test_state();
        let profile = state.profile.read().expect("lock profile");
        let mut profile_index = ProfileIndex::from_profile(&profile);
        drop(profile);
        let points = common::conformance_testing::point_lists::residual(&profile_index);
        let ai_index = points.ai.first().expect("residual AI").point_index;
        let bi_index = points.bi.first().expect("residual BI").point_index;
        let ao_index = points.ao.first().expect("residual AO").point_index;
        let bo_index = points.bo.first().expect("residual BO").point_index;
        let covered_index = AiUid::Monitoring_DECP_EcpConnType as u16;
        profile_index
            .ai_points
            .retain(|index, _| *index == ai_index || *index == covered_index);
        profile_index
            .bi_points
            .retain(|index, _| *index == bi_index);
        profile_index
            .ao_points
            .retain(|index, _| *index == ao_index);
        profile_index
            .bo_points
            .retain(|index, _| *index == bo_index);
        *state.profile_index.write().expect("lock profile index") = Arc::new(profile_index);

        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(EventCapture(Arc::clone(&events)));
        tracing::subscriber::with_default(subscriber, || residual(&state));
        let events = events.lock().expect("lock captured events");
        assert_eq!(events.len(), 1);
        assert!(!events[0].pass);
        assert_eq!(events[0].comments.len(), 4);
        let indices: HashSet<_> = events[0]
            .comments
            .iter()
            .map(|comment| comment.index.clone())
            .collect();
        assert_eq!(
            indices,
            HashSet::from([
                format!("AI{ai_index}"),
                format!("BI{bi_index}"),
                format!("AO{ao_index}"),
                format!("BO{bo_index}"),
            ])
        );
    }

    #[test]
    fn residual_requires_writes_without_configured_ai_values() {
        let state = test_state();
        let profile = state.profile.read().expect("lock profile");
        let mut profile_index = ProfileIndex::from_profile(&profile);
        drop(profile);
        assert!(!profile_index.ao_to_ai.contains_key(&3));
        assert_eq!(profile_index.ao_to_ai.get(&257), Some(&341));
        assert!(!profile_index.ai_points.contains_key(&341));
        profile_index.ai_points.clear();
        profile_index.bi_points.clear();
        profile_index.bo_points.clear();
        profile_index
            .ao_points
            .retain(|index, _| *index == 3 || *index == 257);
        let expected_3 = expected_plain_ao_value(3, &profile_index)
            .expect("valid expected AO3")
            .expect("AO3 has expected value");
        let expected_257 = expected_plain_ao_value(257, &profile_index)
            .expect("valid expected AO257")
            .expect("AO257 has expected value");
        *state.profile_index.write().expect("lock profile index") = Arc::new(profile_index);

        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(EventCapture(Arc::clone(&events)));
        tracing::subscriber::with_default(subscriber, || {
            residual(&state);
            state.record_ao_write(3, expected_3);
            state.record_ao_write(257, expected_257);
            residual(&state);
        });
        let events = events.lock().expect("lock captured events");
        assert_eq!(events.len(), 2);
        assert!(!events[0].pass);
        assert_eq!(events[0].comments.len(), 2);
        assert!(events[0].comments.iter().all(|comment| !comment.passed));
        assert!(events[1].pass);
        assert_eq!(events[1].comments.len(), 4);
        assert!(events[1].comments.iter().all(|comment| comment.passed));
    }

    #[test]
    fn run_test_checks_points_without_generated_uids() {
        let state = test_state();
        let profile = state.profile_index.read().expect("lock profile index");
        let mut ai = profile.ai_points.values().next().expect("AI point").clone();
        let mut bi = profile.bi_points.values().next().expect("BI point").clone();
        let mut ao = profile.ao_points.values().next().expect("AO point").clone();
        let mut bo = profile.bo_points.values().next().expect("BO point").clone();
        drop(profile);
        ai.point_index = u16::MAX;
        bi.point_index = u16::MAX;
        ao.point_index = u16::MAX;
        bo.point_index = u16::MAX;
        ai.iec_61850_uid = "custom-point".to_owned();
        bi.iec_61850_uid = "custom-point".to_owned();
        ao.iec_61850_uid = "custom-point".to_owned();
        bo.iec_61850_uid = "custom-point".to_owned();
        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(EventCapture(Arc::clone(&events)));
        tracing::subscriber::with_default(subscriber, || {
            run_test(
                &state,
                std::slice::from_ref(&ai),
                std::slice::from_ref(&bi),
                std::slice::from_ref(&ao),
                std::slice::from_ref(&bo),
            );
            let mut received = state
                .latest_transmission_values
                .write()
                .expect("lock received values");
            received.insert(
                format!("analog_input:{}", ai.point_index),
                serde_json::json!({ "value": 0.0 }),
            );
            received.insert(
                format!("binary_input:{}", bi.point_index),
                serde_json::json!({ "value": true }),
            );
            drop(received);
            state.record_ao_write(ao.point_index, TransmissionI32(0));
            state.record_bo_write(bo.point_index, true);
            run_test(
                &state,
                std::slice::from_ref(&ai),
                std::slice::from_ref(&bi),
                std::slice::from_ref(&ao),
                std::slice::from_ref(&bo),
            );
        });
        let events = events.lock().expect("lock captured events");
        assert_eq!(events.len(), 2);
        assert!(!events[0].pass);
        assert!(events[1].pass);
        for event in events.iter() {
            assert_eq!(event.comments.len(), 4);
            for (comment, prefix) in event.comments.iter().zip(["AI", "BI", "AO", "BO"]) {
                assert_eq!(comment.index, format!("{prefix}{}", u16::MAX));
                assert_eq!(comment.uid, "custom-point");
                assert_eq!(comment.passed, event.pass);
            }
        }
    }

    #[test]
    fn point_checks_report_successes_and_failures() {
        let state = test_state();
        let ai = AiUid::Connect_DCTE3_WinTms;
        let bi = BiUid::Monitoring_CSWI_Pos_1;
        let ao = AoUid::Connect_DCTE3_WinTms;
        let bo = BoUid::Monitoring_CSWI_Pos;
        let profile_index = Arc::clone(&state.profile_index.read().expect("lock profile index"));
        let ai_point = profile_index.ai_points.get(&(ai as u16)).expect("AI point");
        let bi_point = profile_index.bi_points.get(&(bi as u16)).expect("BI point");
        let ao_point = profile_index.ao_points.get(&(ao as u16)).expect("AO point");
        let bo_point = profile_index.bo_points.get(&(bo as u16)).expect("BO point");

        assert!(!validate_ai_received(&state, ai_point).passed);
        assert!(!validate_bi_received(&state, bi_point).passed);
        assert!(!validate_ao_sent(&state, ao_point).passed);
        assert!(!validate_bo_sent(&state, bo_point).passed);
        assert!(validate_ai_in_range(&state, ai_point).is_none());
        assert!(validate_ao_in_range(&state, ao_point).is_none());

        let initial_events = Arc::new(Mutex::new(Vec::new()));
        let subscriber =
            tracing_subscriber::registry().with(EventCapture(Arc::clone(&initial_events)));
        tracing::subscriber::with_default(subscriber, || {
            run_test(
                &state,
                std::slice::from_ref(ai_point),
                std::slice::from_ref(bi_point),
                std::slice::from_ref(ao_point),
                std::slice::from_ref(bo_point),
            );
        });
        let initial_events = initial_events.lock().expect("lock captured events");
        assert_eq!(initial_events.len(), 1);
        assert!(!initial_events[0].pass);
        assert_eq!(initial_events[0].comments.len(), 4);
        assert!(
            initial_events[0]
                .comments
                .iter()
                .all(|comment| comment.check != ConformanceCheck::WithinProfileRange)
        );

        let expected_ai_tx = TransmissionI32::try_from_engineering(
            ai_point.value(),
            ai_point.multiplier(),
            ai_point.offset,
        )
        .expect("valid AI transmission value");

        state
            .latest_transmission_values
            .write()
            .expect("lock received values")
            .insert(
                format!("analog_input:{}", ai as u16),
                serde_json::json!({ "value": f64::from(expected_ai_tx.0) }),
            );
        state
            .latest_transmission_values
            .write()
            .expect("lock received values")
            .insert(
                format!("binary_input:{}", bi as u16),
                serde_json::json!({ "value": true }),
            );
        state.record_ao_write(ao as u16, expected_ai_tx);
        state.record_bo_write(bo as u16, true);
        assert!(validate_ao_in_range(&state, ao_point).is_none());
        state
            .latest_transmission_values
            .write()
            .expect("lock received values")
            .insert(
                format!("analog_output:{}", ao as u16),
                serde_json::json!({ "value": f64::from(expected_ai_tx.0) }),
            );
        assert!(validate_ai_received(&state, ai_point).passed);
        assert!(validate_bi_received(&state, bi_point).passed);
        assert!(validate_ao_sent(&state, ao_point).passed);
        assert!(validate_bo_sent(&state, bo_point).passed);

        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(EventCapture(Arc::clone(&events)));
        tracing::subscriber::with_default(subscriber, || {
            run_test(
                &state,
                std::slice::from_ref(ai_point),
                std::slice::from_ref(bi_point),
                std::slice::from_ref(ao_point),
                std::slice::from_ref(bo_point),
            );
            state.record_ai_range_violation(
                ai as u16,
                TransmissionI32(11),
                TransmissionI32(0),
                TransmissionI32(10),
            );
            state.record_ao_range_violation(
                ao as u16,
                TransmissionI32(12),
                TransmissionI32(0),
                TransmissionI32(10),
            );
            run_test(
                &state,
                std::slice::from_ref(ai_point),
                std::slice::from_ref(bi_point),
                std::slice::from_ref(ao_point),
                std::slice::from_ref(bo_point),
            );
        });
        let events = events.lock().expect("lock captured events");
        assert_eq!(events.len(), 2);
        assert!(events[0].pass);
        assert_eq!(events[0].comments.len(), 10);
        assert!(events[0].comments.iter().all(|comment| comment.passed));
        assert_eq!(
            events[0]
                .comments
                .iter()
                .map(|comment| comment.check)
                .collect::<Vec<_>>(),
            vec![
                ConformanceCheck::ReceivedFromOutstation,
                ConformanceCheck::ReceivedFromOutstation,
                ConformanceCheck::WrittenToOutstation,
                ConformanceCheck::WrittenToOutstation,
                ConformanceCheck::ExpectedValue,
                ConformanceCheck::ExpectedValue,
                ConformanceCheck::ExpectedValue,
                ConformanceCheck::ExpectedValue,
                ConformanceCheck::WithinProfileRange,
                ConformanceCheck::WithinProfileRange,
            ]
        );
        let serialized =
            serde_json::to_value(&events[0].comments[0]).expect("serialize conformance comment");
        assert_eq!(serialized["check"], "received_from_outstation");
        assert_eq!(serialized["passed"], true);
        assert!(!events[1].pass);
        assert_eq!(
            events[1]
                .comments
                .iter()
                .filter(|comment| !comment.passed)
                .count(),
            2
        );
        let range_failures: Vec<_> = events[1]
            .comments
            .iter()
            .filter(|c| c.check == ConformanceCheck::WithinProfileRange)
            .collect();
        assert_eq!(range_failures[0].value, "11");
        assert_eq!(range_failures[1].value, "12");
    }

    #[test]
    fn range_checks_require_points_in_the_profile() {
        let state = test_state();
        let ai = AiUid::Connect_DCTE3_WinTms;
        let ao = AoUid::Connect_DCTE3_WinTms;
        let profile = state.profile.read().expect("lock profile");
        let mut profile_index = ProfileIndex::from_profile(&profile);
        let ai_point = profile_index
            .ai_points
            .get(&(ai as u16))
            .expect("AI point")
            .clone();
        let ao_point = profile_index
            .ao_points
            .get(&(ao as u16))
            .expect("AO point")
            .clone();
        profile_index.ai_points.remove(&(ai as u16));
        profile_index.ao_points.remove(&(ao as u16));
        *state.profile_index.write().expect("lock profile index") = Arc::new(profile_index);
        drop(profile);

        let mut received = state
            .latest_transmission_values
            .write()
            .expect("lock received values");
        received.insert(
            format!("analog_input:{}", ai as u16),
            serde_json::Value::Null,
        );
        received.insert(
            format!("analog_output:{}", ao as u16),
            serde_json::Value::Null,
        );
        drop(received);

        assert!(validate_ai_in_range(&state, &ai_point).is_none());
        assert!(validate_ao_in_range(&state, &ao_point).is_none());
    }

    #[test]
    fn readback_checks_report_matches_and_mismatches() {
        let state = test_state();
        let profile = state.profile.read().expect("lock profile");
        let curve = AiValue::try_from(&profile.ai.curves[0].curve_type).expect("valid curve value");
        let schedule_bc = AiValue::try_from(
            profile.ai.schedules_bc[0]
                .iter_points()
                .into_iter()
                .find(|point| point.assoc_ao.is_some())
                .expect("BC schedule has a writable point"),
        )
        .expect("valid BC schedule value");
        let schedule = AiValue::try_from(
            profile.ai.schedules[0]
                .iter_points()
                .into_iter()
                .find(|point| point.assoc_ao.is_some())
                .expect("schedule has a writable point"),
        )
        .expect("valid schedule value");
        drop(profile);

        state
            .outstation_curve_database
            .write()
            .expect("lock curve database")
            .update_value(curve.index, curve.value);
        state
            .schedule_bc_database
            .write()
            .expect("lock BC schedule database")
            .update_value(schedule_bc.index, schedule_bc.value);
        state
            .schedule_database
            .write()
            .expect("lock schedule database")
            .update_value(schedule.index, schedule.value);

        for (comments, index, entry) in [
            (
                validate_curves_from_outstation(&state),
                format!("AI{}", curve.index),
                "Curve 1",
            ),
            (
                validate_schedule_bc_readback(&state),
                format!("AI{}", schedule_bc.index),
                "BC Schedule 1",
            ),
            (
                validate_schedule_readback(&state),
                format!("AI{}", schedule.index),
                "Schedule 1",
            ),
        ] {
            assert!(
                comments.iter().any(|comment| comment.index == index
                    && comment.passed
                    && comment.message.contains(entry)),
                "missing passing comment for {index}"
            );
        }

        state
            .outstation_curve_database
            .write()
            .expect("lock curve database")
            .update_value(curve.index, TransmissionI32(curve.value.0.wrapping_add(1)));
        state
            .schedule_bc_database
            .write()
            .expect("lock BC schedule database")
            .update_value(
                schedule_bc.index,
                TransmissionI32(schedule_bc.value.0.wrapping_add(1)),
            );
        state
            .schedule_database
            .write()
            .expect("lock schedule database")
            .update_value(
                schedule.index,
                TransmissionI32(schedule.value.0.wrapping_add(1)),
            );

        for (comments, index, entry) in [
            (
                validate_curves_from_outstation(&state),
                format!("AI{}", curve.index),
                "Curve #1",
            ),
            (
                validate_schedule_bc_readback(&state),
                format!("AI{}", schedule_bc.index),
                "BC Schedule 1",
            ),
            (
                validate_schedule_readback(&state),
                format!("AI{}", schedule.index),
                "Schedule 1",
            ),
        ] {
            assert!(
                comments.iter().any(|comment| comment.index == index
                    && !comment.passed
                    && comment.message.contains(entry)),
                "missing failing comment for {index}"
            );
        }
    }

    #[test]
    fn positive_value_checks_detect_mismatches_and_skip_read_only_points() {
        let state = test_state();
        *state.scenario_id.lock().unwrap() = ScenarioId::ModifyPoints.as_str().to_owned();
        let profile_index = Arc::clone(&state.profile_index.read().unwrap());

        // AO-paired AI/AO pair
        let ai_idx = AiUid::Connect_DCTE3_WinTms as u16;
        let ao_idx = AoUid::Connect_DCTE3_WinTms as u16;
        let ai_point = &profile_index.ai_points[&ai_idx];
        let ao_point = &profile_index.ao_points[&ao_idx];
        let expected_tx = TransmissionI32::try_from_engineering(
            ai_point.value(),
            ai_point.multiplier(),
            ai_point.offset,
        )
        .unwrap();

        // Read-only AI point (no paired AO)
        let ro_ai_idx = AiUid::Monitoring_DECP_EcpConnType as u16;
        let ro_ai = &profile_index.ai_points[&ro_ai_idx];
        assert!(!profile_index.ai_to_ao.contains_key(&ro_ai_idx));

        // Paired BO/BI
        let bi_idx = BiUid::Monitoring_CSWI_Pos_1 as u16;
        let bo_idx = BoUid::Monitoring_CSWI_Pos as u16;
        let bi_point = &profile_index.bi_points[&bi_idx];
        let bo_point = &profile_index.bo_points[&bo_idx];

        // Read-only BI point (no paired BO)
        let ro_bi_idx = *profile_index
            .bi_points
            .keys()
            .find(|idx| !profile_index.bi_to_bo.contains_key(idx))
            .expect("read-only BI exists");
        let ro_bi = &profile_index.bi_points[&ro_bi_idx];

        // Seed wrong AI value (still in range) and false BI value
        let wrong_tx = TransmissionI32(expected_tx.0 + 1);
        {
            let mut latest = state.latest_transmission_values.write().unwrap();
            latest.insert(
                format!("analog_input:{ai_idx}"),
                serde_json::json!({ "value": f64::from(wrong_tx.0) }),
            );
            latest.insert(
                format!("analog_output:{ao_idx}"),
                serde_json::json!({ "value": f64::from(wrong_tx.0) }),
            );
            latest.insert(
                format!("analog_input:{ro_ai_idx}"),
                serde_json::json!({ "value": 999.0 }),
            );
            latest.insert(
                format!("binary_input:{bi_idx}"),
                serde_json::json!({ "value": false }),
            );
            latest.insert(
                format!("binary_input:{ro_bi_idx}"),
                serde_json::json!({ "value": false }),
            );
        }
        state.record_ao_write(ao_idx, expected_tx);
        state.record_bo_write(bo_idx, true);

        // Read-only AI and BI must NOT emit ExpectedValue
        assert!(validate_ai_value_matches(&state, ro_ai).is_none());
        assert!(validate_bi_value_matches(&state, ro_bi).is_none());

        // Paired AI, AO status, and BI must fail ExpectedValue
        let ai_check = validate_ai_value_matches(&state, ai_point).expect("paired AI check");
        assert_eq!(ai_check.check, ConformanceCheck::ExpectedValue);
        assert!(!ai_check.passed);

        let ao_check = validate_ao_value_matches(&state, ao_point).expect("paired AO check");
        assert_eq!(ao_check.check, ConformanceCheck::ExpectedValue);
        assert!(!ao_check.passed);

        let bi_check = validate_bi_value_matches(&state, bi_point).expect("paired BI check");
        assert_eq!(bi_check.check, ConformanceCheck::ExpectedValue);
        assert!(!bi_check.passed);

        // Correcting values makes all ExpectedValue checks pass
        {
            let mut latest = state.latest_transmission_values.write().unwrap();
            latest.insert(
                format!("analog_input:{ai_idx}"),
                serde_json::json!({ "value": f64::from(expected_tx.0) }),
            );
            latest.insert(
                format!("analog_output:{ao_idx}"),
                serde_json::json!({ "value": f64::from(expected_tx.0) }),
            );
            latest.insert(
                format!("binary_input:{bi_idx}"),
                serde_json::json!({ "value": true }),
            );
        }
        assert!(validate_ai_value_matches(&state, ai_point).unwrap().passed);
        assert!(validate_ao_value_matches(&state, ao_point).unwrap().passed);
        assert!(validate_bi_value_matches(&state, bi_point).unwrap().passed);
        assert!(validate_bo_value_matches(&state, bo_point).unwrap().passed);
    }

    #[test]
    fn bounds_scenario_passes_only_when_every_oob_write_is_rejected_and_ai_unchanged() {
        let state = test_state();
        let ai1 = AiUid::Connect_DCTE3_WinTms as u16;
        let ao1 = AoUid::Connect_DCTE3_WinTms as u16;
        let ai2 = AiUid::Connect_DCTE3_RvrtTms as u16;
        let ao2 = AoUid::Connect_DCTE3_RvrtTms as u16;

        // Simulate prior scenario observations before resetting into lower_bounds
        {
            let mut latest = state.latest_transmission_values.write().unwrap();
            latest.insert(
                format!("analog_input:{ai1}"),
                serde_json::json!({ "value": 5.0 }),
            );
            latest.insert(
                format!("analog_input:{ai2}"),
                serde_json::json!({ "value": 7.0 }),
            );
        }
        state.reset_conformance_state();
        assert_eq!(
            state.prior_ai_values.read().unwrap().get(&ai1),
            Some(&TransmissionI32(5))
        );

        // Set scenario profile AI1 and AI2 below their base AO minimums
        let mut scenario_profile = (*state.base_profile).clone().into_unvalidated();
        let base_ao1_min = state.base_profile_index.ao_points[&ao1].minimum();
        let base_ao2_min = state.base_profile_index.ao_points[&ao2].minimum();
        let oob1 = TransmissionI32(base_ao1_min.0 - 1);
        let oob2 = TransmissionI32(base_ao2_min.0 - 1);
        for (ai_idx, oob) in [(ai1, oob1), (ai2, oob2)] {
            let pt = state.base_profile_index.ai_points[&ai_idx].clone();
            let new_min = common::profile::values::EngineeringF64::from_transmitted(
                pt.minimum().min(oob),
                pt.multiplier(),
                pt.offset,
            );
            let new_max = common::profile::values::EngineeringF64::from_transmitted(
                pt.maximum().max(oob),
                pt.multiplier(),
                pt.offset,
            );
            let target_eng = common::profile::values::EngineeringF64::from_transmitted(
                oob,
                pt.multiplier(),
                pt.offset,
            );
            scenario_profile
                .set_ai_point(&pt, |p| {
                    p.set_eng_bounds(new_min, new_max)?;
                    p.set_value(target_eng)
                })
                .expect("set OOB AI point");
        }
        let scenario_profile = Arc::new(scenario_profile.into_validated().unwrap());
        let scenario_index = Arc::new(ProfileIndex::from_profile(&scenario_profile));
        *state.profile.write().unwrap() = scenario_profile;
        *state.profile_index.write().unwrap() = Arc::clone(&scenario_index);
        *state.scenario_id.lock().unwrap() = ScenarioId::BelowLowerBounds.as_str().to_owned();

        // Outstation rejects both OOB writes and keeps prior AI values (5 and 7)
        {
            let mut latest = state.latest_transmission_values.write().unwrap();
            latest.insert(
                format!("analog_input:{ai1}"),
                serde_json::json!({ "value": 5.0 }),
            );
            latest.insert(
                format!("analog_input:{ai2}"),
                serde_json::json!({ "value": 7.0 }),
            );
        }

        let ais = vec![
            scenario_index.ai_points[&ai1].clone(),
            scenario_index.ai_points[&ai2].clone(),
        ];
        let aos = vec![
            scenario_index.ao_points[&ao1].clone(),
            scenario_index.ao_points[&ao2].clone(),
        ];

        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(EventCapture(Arc::clone(&events)));
        tracing::subscriber::with_default(subscriber, || {
            run_test(&state, &ais, &[], &aos, &[]);

            // Now simulate a partial bug: 1 of 2 OOB writes is accepted and updates AI2
            state.record_ao_write(ao2, oob2);
            state.latest_transmission_values.write().unwrap().insert(
                format!("analog_input:{ai2}"),
                serde_json::json!({ "value": f64::from(oob2.0) }),
            );
            run_test(&state, &ais, &[], &aos, &[]);
        });
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert!(events[0].pass, "all OOB writes rejected must pass");
        assert!(!events[1].pass, "1 of 2 OOB writes accepted must fail test");
        assert!(
            events[1]
                .comments
                .iter()
                .any(|c| c.index == format!("AO{ao2}") && !c.passed)
        );
        assert!(events[1].comments.iter().any(|c| {
            c.index == format!("AI{ai2}") && c.check == ConformanceCheck::ExpectedValue && !c.passed
        }));
    }

    #[test]
    fn unsupported_scenario_requires_rejection_and_omission() {
        let state = test_state();
        *state.scenario_id.lock().unwrap() = ScenarioId::Unsupported.as_str().to_owned();
        let profile_index = Arc::clone(&state.profile_index.read().unwrap());
        let ai_point = profile_index.ai_points[&(AiUid::Connect_DCTE3_WinTms as u16)].clone();
        let bi_point = profile_index.bi_points[&(BiUid::Monitoring_CSWI_Pos_1 as u16)].clone();
        let ao_point = profile_index.ao_points[&(AoUid::Connect_DCTE3_WinTms as u16)].clone();
        let bo_point = profile_index.bo_points[&(BoUid::Monitoring_CSWI_Pos as u16)].clone();

        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(EventCapture(Arc::clone(&events)));
        tracing::subscriber::with_default(subscriber, || {
            // Nothing received or accepted -> passes
            run_test(
                &state,
                std::slice::from_ref(&ai_point),
                std::slice::from_ref(&bi_point),
                std::slice::from_ref(&ao_point),
                std::slice::from_ref(&bo_point),
            );
            // Buggy outstation accepts 1 unsupported AO write -> fails
            state.record_ao_write(ao_point.point_index, TransmissionI32(0));
            run_test(
                &state,
                std::slice::from_ref(&ai_point),
                std::slice::from_ref(&bi_point),
                std::slice::from_ref(&ao_point),
                std::slice::from_ref(&bo_point),
            );
        });
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert!(events[0].pass);
        assert!(!events[1].pass);
        assert!(
            events[1]
                .comments
                .iter()
                .any(|c| c.index == format!("AO{}", ao_point.point_index) && !c.passed)
        );
    }

    #[test]
    fn max_curves_passes_when_extra_entry_rejected_and_fails_when_accepted() {
        let state = test_state();
        let mut expanded = (*state.base_profile).clone().into_unvalidated();
        let extra = expanded.ai.curves.last().cloned().expect("curve exists");
        expanded.ai.curves.push(extra);
        let expanded = Arc::new(expanded.into_validated().unwrap());
        let total_curves = expanded.ai.curves.len() as u16;
        let base_max = state.base_profile.ai.curves.len() as u16;
        assert_eq!(total_curves, base_max + 1);

        *state.profile.write().unwrap() = Arc::clone(&expanded);
        *state.profile_index.write().unwrap() = Arc::new(ProfileIndex::from_profile(&expanded));
        *state.outstation_curve_database.write().unwrap() =
            CurveDatabase::from_profile(&expanded, total_curves, AiUid::Curve_DGSMn_InCrv);
        *state.scenario_id.lock().unwrap() = ScenarioId::MaxCurves.as_str().to_owned();

        // Populate exact readbacks for entries 1..=base_max; leave entry base_max + 1 empty
        {
            let profile_index = state.profile_index.read().unwrap();
            let mut db = state.outstation_curve_database.write().unwrap();
            for (idx, curve) in expanded
                .ai
                .curves
                .iter()
                .take(base_max as usize)
                .enumerate()
            {
                let entry_num = (idx as u16) + 1;
                db.set_active_entry(entry_num);
                for pt in curve.iter_points() {
                    if profile_index.ai_to_ao.contains_key(&pt.point_index)
                        && let Ok(ai_val) = AiValue::try_from(pt)
                        && ai_val.value.0 != i32::MIN
                    {
                        db.update_value(ai_val.index, ai_val.value);
                    }
                }
            }
        }

        let pass_comments = validate_curves_from_outstation(&state);
        assert!(
            pass_comments.iter().all(|c| c.passed),
            "unexpected failures: {:?}",
            pass_comments
                .iter()
                .filter(|c| !c.passed)
                .collect::<Vec<_>>()
        );
        assert!(
            pass_comments
                .iter()
                .any(|c| c.index == format!("Curve {total_curves}") && c.passed)
        );

        // Now simulate a buggy outstation returning readback for entry base_max + 1
        {
            let mut db = state.outstation_curve_database.write().unwrap();
            db.set_active_entry(total_curves);
            let sample = AiValue::try_from(&expanded.ai.curves[0].curve_type).unwrap();
            db.update_value(sample.index, sample.value);
        }
        let fail_comments = validate_curves_from_outstation(&state);
        assert!(
            fail_comments
                .iter()
                .any(|c| c.index == format!("Curve {total_curves}") && !c.passed)
        );
    }
}
