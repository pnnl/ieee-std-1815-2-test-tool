use std::sync::Arc;

use common::profile::PicsProfile;
use poem::web::{Data, Json};
use poem::{Route, get, handler};

use crate::models::scenario::Scenario;
use crate::services::job_service::JobService;

#[utoipa::path(
    get,
    path = "/api/scenarios",
    tag = "scenarios",
    responses(
        (status = 200, description = "Pre-loaded conformance test scenarios", body = Vec<Scenario>)
    )
)]
#[handler]
pub async fn list_scenarios(scenarios: Data<&Arc<Vec<Scenario>>>) -> Json<Vec<Scenario>> {
    Json(scenarios.as_ref().clone())
}

#[utoipa::path(
    post,
    path = "/api/scenarios",
    tag = "scenarios",
    request_body = PicsProfile,
    responses(
        (status = 200, description = "Conformance test scenarios for the submitted profile", body = Vec<Scenario>),
        (status = 400, description = "Invalid profile or unsupported scenario configuration")
    )
)]
#[handler]
pub async fn scenarios_for_profile(
    service: Data<&Arc<JobService>>,
    body: Json<PicsProfile>,
) -> poem::Result<Json<Vec<Scenario>>> {
    let profile = body.0.into_validated().map_err(|error| {
        poem::Error::from_string(
            format!("Invalid profile: {error}"),
            poem::http::StatusCode::BAD_REQUEST,
        )
    })?;
    service
        .scenarios_for_profile(&profile)
        .map(Json)
        .map_err(|error| poem::Error::from_string(error, poem::http::StatusCode::BAD_REQUEST))
}

pub fn routes() -> Route {
    Route::new().at("/", get(list_scenarios).post(scenarios_for_profile))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::scenario::ExpectedTest;
    use common::conformance_testing::message_structure::TestName;
    use poem::EndpointExt;
    use poem::middleware::AddDataEndpoint;
    use poem::test::{TestClient, TestResponse};

    fn test_scenarios_app(scenarios: Vec<Scenario>) -> AddDataEndpoint<Route, Arc<Vec<Scenario>>> {
        Route::new().nest("/", routes()).data(Arc::new(scenarios))
    }

    #[tokio::test]
    async fn test_scenarios_for_profile_matches_unsupported_applicability() {
        let full_profile = PicsProfile::load_full_profile();
        let scenarios = Arc::new(scenario_generator::generate_scenarios(&full_profile));
        let service = Arc::new(JobService::with_scenarios(
            String::new(),
            scenarios,
            Arc::new(full_profile.clone()),
        ));
        let app = Route::new().nest("/", routes()).data(service);
        let client = TestClient::new(app);
        let mut partial_profile = full_profile.clone().into_unvalidated();
        partial_profile
            .ao
            .points
            .retain(|point| point.point_index != 3);
        for (profile, residual_should_pass) in [
            (full_profile.into_unvalidated(), true),
            (partial_profile, false),
        ] {
            let response = client.post("/").body_json(&profile).send().await;
            response.assert_status_is_ok();
            let scenarios = response.json().await.value().deserialize::<Vec<Scenario>>();
            let unsupported = scenarios
                .iter()
                .find(|scenario| scenario.id == "unsupported")
                .expect("unsupported scenario");
            for test in &unsupported.expected_tests {
                let expected_pass = test.test_id != TestName::RESIDUAL || residual_should_pass;
                assert_eq!(test.should_pass, expected_pass, "{}", test.test_id);
                assert_eq!(test.applicability_note.is_some(), expected_pass);
            }
        }
    }

    #[tokio::test]
    async fn test_list_scenarios_returns_ok() {
        let app = test_scenarios_app(vec![]);
        let client = TestClient::new(app);
        let resp: TestResponse = client.get("/").send().await;
        resp.assert_status_is_ok();
    }

    #[tokio::test]
    async fn test_list_scenarios_returns_empty_array() {
        let app = test_scenarios_app(vec![]);
        let client = TestClient::new(app);
        let resp: TestResponse = client.get("/").send().await;
        resp.assert_status_is_ok();
        let json = resp.json().await;
        let arr = json.value().deserialize::<Vec<Scenario>>();
        assert!(arr.is_empty());
    }

    #[tokio::test]
    async fn test_list_scenarios_returns_loaded_data() {
        let scenarios = vec![
            Scenario {
                id: "configuration".to_string(),
                name: "Configuration".to_string(),
                description: "Test config.".to_string(),
                expected_tests: vec![ExpectedTest {
                    test_id: TestName::MON_001,
                    should_pass: true,
                    applicability_note: Some(
                        "Bounds check N/A: no eligible AO points.".to_string(),
                    ),
                }],
            },
            Scenario {
                id: "unsupported".to_string(),
                name: "Unsupported".to_string(),
                description: "Test unsupported.".to_string(),
                expected_tests: vec![],
            },
        ];
        let app = test_scenarios_app(scenarios);
        let client = TestClient::new(app);
        let resp: TestResponse = client.get("/").send().await;
        resp.assert_status_is_ok();
        let json = resp.json().await;
        let arr = json.value().deserialize::<Vec<Scenario>>();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0].id, "configuration");
        assert_eq!(arr[0].expected_tests.len(), 1);
        assert_eq!(
            arr[0].expected_tests[0].applicability_note.as_deref(),
            Some("Bounds check N/A: no eligible AO points.")
        );
        assert_eq!(arr[1].id, "unsupported");
        assert!(arr[1].expected_tests.is_empty());
    }
}
