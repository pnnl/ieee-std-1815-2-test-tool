//! Shared control station application state.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use common::profile::PicsProfile;
use common::profile::validation::Validated;
use common::profile::values::TransmissionI32;

/// An observed transmission value outside the profile's allowed range.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RangeViolation {
    pub value: TransmissionI32,
    pub min: TransmissionI32,
    pub max: TransmissionI32,
}

/// Shared state for the control station application.
pub(crate) struct ControlStationState {
    /// Latest values per point (key: "type:index"). A landing pad for the most recent AI/BI values received from the outstation.
    pub latest_transmission_values: RwLock<HashMap<String, serde_json::Value>>,
    /// Immutable startup DUT profile (used for base PICS bounds and max curve/schedule limits).
    pub base_profile: Arc<Validated<PicsProfile>>,
    /// Precomputed O(1) lookup index for the startup DUT profile.
    pub base_profile_index: Arc<common::profile::ProfileIndex>,
    /// Active scenario PICS profile.
    pub profile: RwLock<Arc<Validated<PicsProfile>>>,
    /// Precomputed O(1) lookup index for the active scenario profile.
    pub profile_index: RwLock<Arc<common::profile::ProfileIndex>>,
    /// Curve database.
    pub outstation_curve_database: RwLock<common::profile::CurveDatabase>,
    /// Backward-compatible schedule database.
    pub schedule_bc_database: RwLock<common::profile::ScheduleBCDatabase>,
    /// IEEE 1815.2 schedule database.
    pub schedule_database: RwLock<common::profile::ScheduleDatabase>,
    /// Last accepted AO transmission value sent to the outstation per AO index.
    pub sent_ao_values: RwLock<HashMap<u16, TransmissionI32>>,
    /// Last accepted BO boolean command sent to the outstation per BO index.
    pub sent_bo_values: RwLock<HashMap<u16, bool>>,
    /// Snapshot of AI transmission values observed before the current scenario began.
    /// Used by bounds scenarios to confirm rejected writes leave AI readbacks unchanged.
    pub prior_ai_values: RwLock<HashMap<u16, TransmissionI32>>,
    /// Most recent out-of-range violation per AI point index.
    /// Overwritten on each occurrence so only the latest violation is retained.
    pub ai_range_violations: RwLock<HashMap<u16, RangeViolation>>,
    /// Most recent out-of-range violation per AO readback point index.
    pub ao_range_violations: RwLock<HashMap<u16, RangeViolation>>,
    /// Scenario ID shared with ConformanceTrackingLayer for tagging conformance results.
    pub scenario_id: Arc<Mutex<String>>,
}

impl ControlStationState {
    /// Record that an AO write of `value` was accepted by the outstation.
    pub fn record_ao_write(&self, index: u16, value: TransmissionI32) {
        self.sent_ao_values.write().unwrap().insert(index, value);
    }

    /// Record that a BO command of `value` was accepted by the outstation.
    pub fn record_bo_write(&self, index: u16, value: bool) {
        self.sent_bo_values.write().unwrap().insert(index, value);
    }

    /// Record the most recent out-of-range violation for an AI point.
    /// Overwrites any previous violation for the same index.
    pub fn record_ai_range_violation(
        &self,
        index: u16,
        value: TransmissionI32,
        min: TransmissionI32,
        max: TransmissionI32,
    ) {
        self.ai_range_violations
            .write()
            .unwrap()
            .insert(index, RangeViolation { value, min, max });
    }

    /// Record the most recent out-of-range violation for an AO readback point.
    /// Overwrites any previous violation for the same index.
    pub fn record_ao_range_violation(
        &self,
        index: u16,
        value: TransmissionI32,
        min: TransmissionI32,
        max: TransmissionI32,
    ) {
        self.ao_range_violations
            .write()
            .unwrap()
            .insert(index, RangeViolation { value, min, max });
    }

    /// Reset all conformance tracking state between scenarios.
    ///
    /// Snapshots any currently observed AI transmission values into `prior_ai_values`,
    /// then clears received AI/BI values, sent AO/BO values, and range violations so
    /// that the next scenario starts with a clean slate.
    pub fn reset_conformance_state(&self) {
        tracing::info!("Resetting conformance tracking state for new scenario");
        let mut latest = self.latest_transmission_values.write().unwrap();
        let mut prior = self.prior_ai_values.write().unwrap();
        prior.clear();
        for (key, record) in latest.iter() {
            if let Some(index_str) = key.strip_prefix("analog_input:")
                && let Ok(index) = index_str.parse::<u16>()
                && let Some(raw) = record.get("value").and_then(|v| v.as_f64())
                && raw.is_finite()
                && raw >= i32::MIN as f64
                && raw <= i32::MAX as f64
            {
                prior.insert(index, TransmissionI32(raw as i32));
            }
        }
        drop(prior);
        latest.clear();
        drop(latest);
        self.sent_ao_values.write().unwrap().clear();
        self.sent_bo_values.write().unwrap().clear();
        self.ai_range_violations.write().unwrap().clear();
        self.ao_range_violations.write().unwrap().clear();
    }
}
