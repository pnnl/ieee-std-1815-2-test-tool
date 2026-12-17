use common::conformance_testing::message_structure::TestName;
#[cfg(test)]
use std::collections::HashSet;

use common::profile::validation::{Validated, ValidationErrors};
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;

use common::conformance_testing::point_lists;
use common::profile::{PicsProfile, ProfileIndex};

use crate::update_profile::{is_multiplex_selector_ai, is_multiplex_selector_ao};

/// A single expected test result within a scenario.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ExpectedTest {
    pub test_id: TestName,
    pub should_pass: bool,
    /// Explains the scenario operation's applicability without changing the test outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applicability_note: Option<String>,
}

/// A test scenario with its expected outcomes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Scenario {
    pub id: String,
    pub name: String,
    pub description: String,
    pub expected_tests: Vec<ExpectedTest>,
}

/// Identifies a test scenario.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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

fn all_pass() -> Vec<ExpectedTest> {
    TestName::iter()
        .map(|id: TestName| ExpectedTest {
            test_id: id,
            should_pass: true,
            applicability_note: None,
        })
        .collect()
}

fn all_fail() -> Vec<ExpectedTest> {
    TestName::iter()
        .map(|id: TestName| ExpectedTest {
            test_id: id,
            should_pass: false,
            applicability_note: None,
        })
        .collect()
}

/// Bounds scenarios change AI values. AOs without a configured AI are written
/// with a fallback value clamped to their normal range, so they are not eligible.
fn test_has_bounds_eligible_ao(test_id: &TestName, profile: &ProfileIndex) -> bool {
    points_for_test(test_id, profile).ao.iter().any(|ao| {
        !is_multiplex_selector_ao(ao.point_index)
            && profile.ao_to_ai.get(&ao.point_index).is_some_and(|ai| {
                !is_multiplex_selector_ai(*ai) && profile.ai_points.contains_key(ai)
            })
    })
}

fn points_for_test(test_id: &TestName, profile: &ProfileIndex) -> point_lists::ConformancePoints {
    match test_id {
        TestName::MON_001 => point_lists::mon_001(profile),
        TestName::RESIDUAL => point_lists::residual(profile),
        TestName::ALARM_001 => point_lists::alarm_001(profile),
        TestName::CONN_001 => point_lists::conn_001(profile),
        TestName::SERV_001 => point_lists::serv_001(profile),
        TestName::OP_001 => point_lists::op_001(profile),
        TestName::CURVE_001 => point_lists::curve_001(profile),
        TestName::CURVE_002 => point_lists::curve_002(profile),
        TestName::CURVE_003 => point_lists::curve_003(profile),
        TestName::VRT_001 => point_lists::vrt_001(profile),
        TestName::FRT_001 => point_lists::frt_001(profile),
        TestName::FW_001 => point_lists::fw_001(profile),
        TestName::DRCS_001 => point_lists::drcs_001(profile),
        TestName::DVW_001 => point_lists::dvw_001(profile),
        TestName::APL_001 => point_lists::apl_001(profile),
        TestName::CHG_001 => point_lists::chg_001(profile),
        TestName::CCM_001 => point_lists::ccm_001(profile),
        TestName::APR1_001 => point_lists::apr1_001(profile),
        TestName::APR2_001 => point_lists::apr2_001(profile),
        TestName::APR3_001 => point_lists::apr3_001(profile),
        TestName::AGC_001 => point_lists::agc_001(profile),
        TestName::APS_001 => point_lists::aps_001(profile),
        TestName::VW_001 => point_lists::vw_001(profile),
        TestName::FWC_001 => point_lists::fwc_001(profile),
        TestName::CVAR_001 => point_lists::cvar_001(profile),
        TestName::FPF_001 => point_lists::fpf_001(profile),
        TestName::VV_001 => point_lists::vv_001(profile),
        TestName::WV_001 => point_lists::wv_001(profile),
        TestName::PFC_001 => point_lists::pfc_001(profile),
        TestName::PSIG_001 => point_lists::psig_001(profile),
        TestName::SCHED_001 => point_lists::sched_001(profile),
        TestName::SCHED_002 => point_lists::sched_002(profile),
    }
}

fn bounds_expected_tests(profile: &Validated<PicsProfile>) -> Vec<ExpectedTest> {
    let profile_index = ProfileIndex::from_profile(profile);
    TestName::iter()
        .map(|test_id| {
            let should_pass = !test_has_bounds_eligible_ao(&test_id, &profile_index);
            ExpectedTest {
                test_id,
                should_pass,
                applicability_note: should_pass
                    .then(|| "Bounds check N/A: no eligible AO points.".to_string()),
            }
        })
        .collect()
}

pub fn configure_bounds_expectations(scenarios: &mut [Scenario], profile: &Validated<PicsProfile>) {
    let expected = bounds_expected_tests(profile);
    for scenario in scenarios
        .iter_mut()
        .filter(|scenario| matches!(scenario.id.as_str(), "lower_bounds" | "upper_bounds"))
    {
        for test in &mut scenario.expected_tests {
            if let Some(expectation) = expected.iter().find(|entry| entry.test_id == test.test_id) {
                test.clone_from(expectation);
            }
        }
    }
}

pub fn configure_unsupported_expectations(
    scenarios: &mut [Scenario],
    profile: &Validated<PicsProfile>,
    full_profile: &Validated<PicsProfile>,
) -> Result<(), ValidationErrors> {
    let unsupported_profile = crate::update_profile::update_profile(
        &ScenarioId::Unsupported,
        profile.clone(),
        full_profile,
    )?;
    let unsupported_profile_index = ProfileIndex::from_profile(&unsupported_profile);
    for scenario in scenarios
        .iter_mut()
        .filter(|scenario| scenario.id == "unsupported")
    {
        for test in &mut scenario.expected_tests {
            let points = points_for_test(&test.test_id, &unsupported_profile_index);
            let has_readback_checks = match test.test_id {
                TestName::CURVE_001 | TestName::CURVE_002 | TestName::CURVE_003 => {
                    !unsupported_profile.ai.curves.is_empty()
                }
                TestName::SCHED_001 => !unsupported_profile.ai.schedules_bc.is_empty(),
                TestName::SCHED_002 => !unsupported_profile.ai.schedules.is_empty(),
                _ => false,
            };
            test.should_pass = points.ai.is_empty()
                && points.bi.is_empty()
                && points.ao.is_empty()
                && points.bo.is_empty()
                && !has_readback_checks;
            test.applicability_note = test
                .should_pass
                .then(|| "Unsupported check N/A: no unsupported points.".to_string());
        }
    }
    Ok(())
}

/// Generate the full list of test scenarios with expected outcomes derived from the
/// given profile. The lower/upper bounds expected tests are computed dynamically:
/// only tests with AO writes driven by configured AI values are eligible to fail.
pub fn generate_scenarios(profile: &Validated<PicsProfile>) -> Vec<Scenario> {
    let bounds_expected_tests = bounds_expected_tests(profile);

    let curve_expected_tests: Vec<ExpectedTest> = TestName::iter()
        .map(|test_id| {
            let should_pass = !matches!(
                test_id,
                TestName::CURVE_001 | TestName::CURVE_002 | TestName::CURVE_003
            );
            ExpectedTest {
                test_id,
                should_pass,
                applicability_note: None,
            }
        })
        .collect();

    let schedule_expected_tests: Vec<ExpectedTest> = TestName::iter()
        .map(|test_id| {
            let should_pass = !matches!(test_id, TestName::SCHED_001 | TestName::SCHED_002);
            ExpectedTest {
                test_id,
                should_pass,
                applicability_note: None,
            }
        })
        .collect();

    vec![
        Scenario {
            id: ScenarioId::Configuration.as_str().to_string(),
            name: "Configuration".to_string(),
            description: "Use base PICS and verify the outstation has accurately ingested PICS."
                .to_string(),
            expected_tests: all_pass(),
        },
        Scenario {
            id: ScenarioId::ModifyPoints.as_str().to_string(),
            name: "Modify Points".to_string(),
            description:
                "Update all points that can be modified within boundaries, including curves and \
                schedules if supported."
                    .to_string(),
            expected_tests: all_pass(),
        },
        Scenario {
            id: ScenarioId::Unsupported.as_str().to_string(),
            name: "Unsupported".to_string(),
            description: "Attempt to modify all points that are not supported.".to_string(),
            expected_tests: all_fail(),
        },
        Scenario {
            id: ScenarioId::BelowLowerBounds.as_str().to_string(),
            name: "Lower Bounds".to_string(),
            description: "Attempt to modify all points outside their minimum values. \
                Only tests with eligible AO points are expected to fail."
                .to_string(),
            expected_tests: bounds_expected_tests.clone(),
        },
        Scenario {
            id: ScenarioId::AboveUpperBounds.as_str().to_string(),
            name: "Upper Bounds".to_string(),
            description: "Attempt to modify all points outside their maximum values. \
                Only tests with eligible AO points are expected to fail."
                .to_string(),
            expected_tests: bounds_expected_tests,
        },
        Scenario {
            id: ScenarioId::MaxCurves.as_str().to_string(),
            name: "Max Curves".to_string(),
            description: "Attempt to add more than the maximum number of curves.".to_string(),
            expected_tests: curve_expected_tests,
        },
        Scenario {
            id: ScenarioId::MaxSchedules.as_str().to_string(),
            name: "Max Schedules".to_string(),
            description: "Attempt to add more than the maximum number of schedules.".to_string(),
            expected_tests: schedule_expected_tests,
        },
        Scenario {
            id: ScenarioId::Functional.as_str().to_string(),
            name: "Functional".to_string(),
            description:
                "Allow EUT to run until all scheduled modes have finished without repeating."
                    .to_string(),
            // Functional scenarios have no pre-defined pass/fail expectations — they are
            // observational runs where the operator validates the output manually.
            expected_tests: vec![],
        },
        Scenario {
            id: ScenarioId::FunctionalRepeat.as_str().to_string(),
            name: "Functional Repeat".to_string(),
            description:
                "Allow EUT to run until all schedules have finished, with each one repeating once."
                    .to_string(),
            // See comment on Functional above.
            expected_tests: vec![],
        },
    ]
}

#[cfg(test)]
mod tests {
    use common::profile::validation::Validated;

    use super::*;

    fn load_default_profile() -> Validated<PicsProfile> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../data/profiles/full.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let parsed_profile: PicsProfile = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));

        PicsProfile::into_validated(parsed_profile)
            .unwrap_or_else(|e| panic!("profile validation failed: {e:?}"))
    }

    #[test]
    fn test_scenario_id_round_trips() {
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

    #[test]
    fn test_configuration_all_pass() {
        let profile = load_default_profile();
        let scenarios = generate_scenarios(&profile);
        let config = scenarios.iter().find(|s| s.id == "configuration").unwrap();
        assert!(config.expected_tests.iter().all(|t| t.should_pass));
    }

    #[test]
    fn test_unsupported_full_profile_has_no_applicable_checks() {
        let profile = load_default_profile();
        let mut scenarios = generate_scenarios(&profile);
        configure_unsupported_expectations(&mut scenarios, &profile, &profile)
            .expect("configure unsupported expectations");
        let unsupported = scenarios.iter().find(|s| s.id == "unsupported").unwrap();
        assert!(
            !unsupported.expected_tests.is_empty(),
            "unsupported should have expected tests"
        );
        assert!(unsupported.expected_tests.iter().all(|test| {
            test.should_pass
                && test.applicability_note.as_deref()
                    == Some("Unsupported check N/A: no unsupported points.")
        }));
    }

    #[test]
    fn test_unsupported_expectations_cover_only_missing_groups() {
        let full_profile = load_default_profile();
        let mut profile = full_profile.clone().into_unvalidated();
        let monitoring_index = common::uids::ai_uid::AiUid::Monitoring_DECP_EcpConnType as u16;
        profile
            .ai
            .points
            .retain(|point| point.point_index != monitoring_index);
        profile.ao.points.retain(|point| point.point_index != 3);
        profile.ai.curves.clear();
        profile.ai.schedules_bc.clear();
        profile.ai.schedules.clear();
        let profile = profile.into_validated().expect("valid partial profile");
        let original = generate_scenarios(&full_profile);
        let mut scenarios = original.clone();
        configure_unsupported_expectations(&mut scenarios, &profile, &full_profile)
            .expect("configure unsupported expectations");
        let unsupported = scenarios
            .iter()
            .find(|scenario| scenario.id == "unsupported")
            .expect("unsupported scenario");
        let failures: HashSet<_> = unsupported
            .expected_tests
            .iter()
            .filter(|test| !test.should_pass)
            .map(|test| test.test_id)
            .collect();
        assert_eq!(
            failures,
            HashSet::from([
                TestName::MON_001,
                TestName::RESIDUAL,
                TestName::CURVE_001,
                TestName::CURVE_002,
                TestName::CURVE_003,
                TestName::SCHED_001,
                TestName::SCHED_002,
            ])
        );
        for test in &unsupported.expected_tests {
            assert_eq!(test.applicability_note.is_some(), test.should_pass);
        }
        assert_eq!(
            scenarios
                .iter()
                .filter(|scenario| scenario.id != "unsupported")
                .collect::<Vec<_>>(),
            original
                .iter()
                .filter(|scenario| scenario.id != "unsupported")
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_lower_bounds_cvar_fails() {
        let profile = load_default_profile();
        let scenarios = generate_scenarios(&profile);
        let lower = scenarios.iter().find(|s| s.id == "lower_bounds").unwrap();
        let cvar = lower
            .expected_tests
            .iter()
            .find(|t| t.test_id == TestName::CVAR_001);
        // CVAR_001 has AO points → should fail
        assert_eq!(cvar.map(|t| t.should_pass), Some(false));
    }

    #[test]
    fn test_lower_bounds_mon_passes() {
        let profile = load_default_profile();
        let scenarios = generate_scenarios(&profile);
        let lower = scenarios.iter().find(|s| s.id == "lower_bounds").unwrap();
        let mon = lower
            .expected_tests
            .iter()
            .find(|t| t.test_id == TestName::MON_001);
        // MON_001 has no AO points → should pass
        assert_eq!(mon.map(|t| t.should_pass), Some(true));
    }

    #[test]
    fn residual_bounds_are_not_applicable_to_unpaired_outputs() {
        let full_profile = load_default_profile();
        let mut profile = full_profile.clone().into_unvalidated();
        profile.ai = Default::default();
        profile.ao = common::profile::AnalogOutputs {
            points: profile
                .ao
                .points
                .into_iter()
                .filter(|point| point.point_index == 3)
                .collect(),
            ..Default::default()
        };
        let profile = profile.into_validated().unwrap();
        let points = point_lists::residual(&ProfileIndex::from_profile(&profile));
        assert_eq!(points.ao.len(), 1);
        assert_eq!(points.ao[0].point_index, 3);

        let mut scenarios = generate_scenarios(&full_profile);
        configure_bounds_expectations(&mut scenarios, &profile);
        for scenario in scenarios
            .iter()
            .filter(|s| matches!(s.id.as_str(), "lower_bounds" | "upper_bounds"))
        {
            let residual = scenario
                .expected_tests
                .iter()
                .find(|test| test.test_id == TestName::RESIDUAL)
                .unwrap();
            assert!(residual.should_pass);
            assert_eq!(
                residual.applicability_note.as_deref(),
                Some("Bounds check N/A: no eligible AO points.")
            );
        }
    }

    #[test]
    fn test_bounds_applicability_and_expected_failures() {
        let scenarios = generate_scenarios(&load_default_profile());
        for scenario in &scenarios {
            if !matches!(scenario.id.as_str(), "lower_bounds" | "upper_bounds") {
                assert!(
                    scenario
                        .expected_tests
                        .iter()
                        .all(|t| t.applicability_note.is_none())
                );
                continue;
            }

            let expected_failures: HashSet<_> = scenario
                .expected_tests
                .iter()
                .filter(|t| !t.should_pass)
                .map(|t| t.test_id)
                .collect();
            assert_eq!(
                expected_failures,
                HashSet::from([
                    TestName::RESIDUAL,
                    TestName::CONN_001,
                    TestName::SERV_001,
                    TestName::VRT_001,
                    TestName::FRT_001,
                    TestName::FW_001,
                    TestName::DRCS_001,
                    TestName::DVW_001,
                    TestName::APL_001,
                    TestName::CHG_001,
                    TestName::CCM_001,
                    TestName::APR1_001,
                    TestName::APR2_001,
                    TestName::APR3_001,
                    TestName::AGC_001,
                    TestName::APS_001,
                    TestName::VW_001,
                    TestName::FWC_001,
                    TestName::CVAR_001,
                    TestName::FPF_001,
                    TestName::VV_001,
                    TestName::WV_001,
                    TestName::PFC_001,
                    TestName::PSIG_001,
                    TestName::SCHED_001,
                    TestName::SCHED_002,
                ])
            );

            // Covers MON/ALARM (no AO points) and CURVE tests (selectors only).
            for test in &scenario.expected_tests {
                assert_eq!(
                    test.applicability_note.as_deref(),
                    test.should_pass
                        .then_some("Bounds check N/A: no eligible AO points.")
                );
            }
        }
    }

    #[test]
    fn test_bounds_applicability_when_ao_points_are_absent_from_profile() {
        let mut profile = load_default_profile().into_unvalidated();
        profile.ao = Default::default();
        let profile = PicsProfile::into_validated(profile).unwrap();
        for scenario in generate_scenarios(&profile)
            .into_iter()
            .filter(|s| matches!(s.id.as_str(), "lower_bounds" | "upper_bounds"))
        {
            assert!(
                scenario
                    .expected_tests
                    .iter()
                    .any(|test| test.test_id == TestName::RESIDUAL)
            );
            assert!(scenario.expected_tests.iter().all(|test| {
                test.should_pass
                    && test.applicability_note.as_deref()
                        == Some("Bounds check N/A: no eligible AO points.")
            }));
        }
    }

    #[test]
    fn test_legacy_expected_test_omits_applicability_note() {
        let json = serde_json::json!({ "test_id": "MON_001", "should_pass": true });
        let expected: ExpectedTest = serde_json::from_value(json.clone()).unwrap();
        assert!(expected.applicability_note.is_none());
        assert_eq!(serde_json::to_value(expected).unwrap(), json);
    }
}
