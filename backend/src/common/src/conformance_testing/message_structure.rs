use serde::{Deserialize, Serialize};
use strum::{Display, EnumIter, EnumString};

use crate::uids::{ai_uid::AiUid, ao_uid::AoUid};

/// Identifies a test scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScenarioId {
    Configuration,
    ModifyPoints,
    Unsupported,
    BelowLowerBounds,
    AboveUpperBounds,
    MaxCurves,
    MaxSchedules,
    Functional,
    FunctionalRepeat,
}

impl ScenarioId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::ModifyPoints => "modify_points",
            Self::Unsupported => "unsupported",
            Self::BelowLowerBounds => "lower_bounds",
            Self::AboveUpperBounds => "upper_bounds",
            Self::MaxCurves => "max_curves",
            Self::MaxSchedules => "max_schedules",
            Self::Functional => "functional",
            Self::FunctionalRepeat => "functional_repeat",
        }
    }

    /// Returns true if this scenario performs boundary testing that requires
    /// headroom/footroom on base profile points (avoiding i32::MIN and i32::MAX saturation).
    pub fn requires_boundary_headroom(&self) -> bool {
        matches!(self, Self::BelowLowerBounds | Self::AboveUpperBounds)
    }
}

impl std::fmt::Display for ScenarioId {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.write_str(self.as_str())
    }
}

impl std::str::FromStr for ScenarioId {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "configuration" => Ok(Self::Configuration),
            "modify_points" => Ok(Self::ModifyPoints),
            "unsupported" => Ok(Self::Unsupported),
            "lower_bounds" => Ok(Self::BelowLowerBounds),
            "upper_bounds" => Ok(Self::AboveUpperBounds),
            "max_curves" => Ok(Self::MaxCurves),
            "max_schedules" => Ok(Self::MaxSchedules),
            "functional" => Ok(Self::Functional),
            "functional_repeat" => Ok(Self::FunctionalRepeat),
            other => Err(format!("Unknown scenario id: '{other}'")),
        }
    }
}

/// Returns true if the AI point is a multiplex edit selector readback point.
/// Modifying these points during scenario profile updates invalidates database multiplexing,
/// so they are bypassed when randomizing, shifting bounds, or checking static default values.
pub fn is_multiplex_selector_ai(point_index: u16) -> bool {
    point_index == AiUid::Curve_DGSMn_InCrv as u16
        || point_index == AiUid::BC_Scheduling_BC_FSCC_Schd as u16
        || point_index == AiUid::Scheduling_FSCC_Schd as u16
}

/// Returns true if the AO point is a multiplex edit selector command point.
pub fn is_multiplex_selector_ao(point_index: u16) -> bool {
    point_index == AoUid::Curve_DGSMn_InCrv as u16
        || point_index == AoUid::BC_Scheduling_BC_FSCC_Schd as u16
        || point_index == AoUid::Scheduling_FSCC_Schd as u16
}

#[allow(non_camel_case_types)]
#[derive(
    Display, EnumIter, EnumString, Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum TestName {
    MON_001,
    SCHED_001,
    SCHED_002,
    ALARM_001,
    CONN_001,
    SERV_001,
    OP_001,
    CURVE_001,
    CURVE_002,
    CURVE_003,
    VRT_001,
    FRT_001,
    FW_001,
    DRCS_001,
    DVW_001,
    APL_001,
    CHG_001,
    CCM_001,
    APR1_001,
    APR2_001,
    APR3_001,
    AGC_001,
    APS_001,
    VW_001,
    FWC_001,
    CVAR_001,
    FPF_001,
    VV_001,
    WV_001,
    PFC_001,
    PSIG_001,
    RESIDUAL,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum ConformanceCheck {
    ReceivedFromOutstation,
    WrittenToOutstation,
    ExpectedValue,
    WithinProfileRange,
    CurveReadbackMatchesProfile,
    ScheduleReadbackMatchesProfile,
    PresentInProfile,
    WrittenByControlStation,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SunSpecComment {
    pub uid: String,
    /// AI27
    pub index: String,
    pub check: ConformanceCheck,
    /// Current value of the data point​. String since this is only
    /// for display purposes.
    pub value: String,
    /// IEEE 1815.2 clause/statement that was failed​
    pub message: String,
    /// Whether the check passed or failed.
    pub passed: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SunSpecMessage {
    pub test: TestName,
    pub scenario_id: String,
    pub timestamp: u64,
    pub pass: bool,
    pub comments: Vec<SunSpecComment>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TestEvent {
    pub pass: bool,
    pub comments: Vec<SunSpecComment>,
}

#[cfg(test)]
mod tests {
    use super::{ConformanceCheck, ScenarioId};

    #[test]
    fn conformance_check_identifiers_round_trip() {
        let checks = [
            (
                ConformanceCheck::ReceivedFromOutstation,
                "received_from_outstation",
            ),
            (
                ConformanceCheck::WrittenToOutstation,
                "written_to_outstation",
            ),
            (ConformanceCheck::ExpectedValue, "expected_value"),
            (ConformanceCheck::WithinProfileRange, "within_profile_range"),
            (
                ConformanceCheck::CurveReadbackMatchesProfile,
                "curve_readback_matches_profile",
            ),
            (
                ConformanceCheck::ScheduleReadbackMatchesProfile,
                "schedule_readback_matches_profile",
            ),
            (ConformanceCheck::PresentInProfile, "present_in_profile"),
            (
                ConformanceCheck::WrittenByControlStation,
                "written_by_control_station",
            ),
        ];

        for (check, identifier) in checks {
            let serialized = serde_json::to_value(check).expect("serialize check");
            assert_eq!(serialized, identifier);
            let deserialized: ConformanceCheck =
                serde_json::from_value(serialized).expect("deserialize check");
            assert_eq!(deserialized, check);
        }
    }

    #[test]
    fn scenario_id_round_trips() {
        let ids = [
            ScenarioId::Configuration,
            ScenarioId::ModifyPoints,
            ScenarioId::Unsupported,
            ScenarioId::BelowLowerBounds,
            ScenarioId::AboveUpperBounds,
            ScenarioId::MaxCurves,
            ScenarioId::MaxSchedules,
            ScenarioId::Functional,
            ScenarioId::FunctionalRepeat,
        ];
        for id in &ids {
            let s = id.as_str();
            let parsed: ScenarioId = s.parse().expect("should parse back");
            assert_eq!(*id, parsed);
        }
    }
}
