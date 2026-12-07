use std::sync::Arc;
use std::time::Duration;

use dnp3::app::{ConnectStrategy, Listener, MaybeAsync};
use dnp3::link::{EndpointAddress, LinkErrorMode};
use dnp3::master::{
    AssociationConfig, AssociationHandle, AssociationHandler, AssociationInformation, Classes,
    EventClasses, MasterChannelConfig, TimeSyncProcedure,
};
use dnp3::tcp::{ClientState, EndpointList, spawn_master_tcp_client};
use tracing::info;

use crate::config::{DEFAULT_MAX_DELAY_MS, DEFAULT_MIN_DELAY_MS};
use crate::data_handlers::RefReadHandler;
use crate::state::ControlStationState;

/// Logs TCP client connection state changes so the test runner can see progress.
pub struct ClientStateListener;

impl Listener<ClientState> for ClientStateListener {
    fn update(&mut self, value: ClientState) -> MaybeAsync<()> {
        match value {
            ClientState::Connecting => tracing::info!("TCP: connecting to outstation..."),
            ClientState::Connected => tracing::info!("TCP: connected to outstation"),
            ClientState::WaitAfterFailedConnect(d) => {
                tracing::warn!(
                    "TCP: connection failed, retrying in {:.1}s",
                    d.as_secs_f32()
                )
            }
            ClientState::WaitAfterDisconnect(d) => {
                tracing::warn!("TCP: disconnected, reconnecting in {:.1}s", d.as_secs_f32())
            }
            ClientState::Disabled => tracing::info!("TCP: channel disabled"),
            ClientState::Shutdown => tracing::info!("TCP: channel shut down"),
        }
        MaybeAsync::ready(())
    }
}

/// AssociationHandler implementation.
#[derive(Copy, Clone)]
pub struct RefAssociationHandler;

impl AssociationHandler for RefAssociationHandler {}

/// AssociationInformation implementation.
#[derive(Copy, Clone)]
pub struct RefAssociationInformation;

impl AssociationInformation for RefAssociationInformation {}

pub async fn create_outstation_association(
    control_station_state: Arc<ControlStationState>,
    control_station_dnp3_address: dnp3::link::EndpointAddress,
    outstation_host: String,
) -> AssociationHandle {
    let channel_config = MasterChannelConfig::new(control_station_dnp3_address);

    // Create connect strategy from reconnect config
    let connect_strategy = ConnectStrategy::new(
        Duration::from_millis(DEFAULT_MIN_DELAY_MS),
        Duration::from_millis(DEFAULT_MAX_DELAY_MS),
        Duration::from_millis(DEFAULT_MIN_DELAY_MS),
    );

    // Create TCP client channel
    let mut channel = spawn_master_tcp_client(
        LinkErrorMode::Close,
        channel_config,
        EndpointList::new(outstation_host.clone(), &[]),
        connect_strategy,
        Box::new(ClientStateListener),
    );

    let mut association_config = AssociationConfig::new(
        EventClasses::all(),
        EventClasses::none(),
        Classes::all(),
        EventClasses::none(),
    );

    association_config.auto_time_sync = Some(TimeSyncProcedure::Lan);
    association_config.keep_alive_timeout = Some(Duration::from_secs(60));

    // Add association
    info!("Creating association with outstation.");
    let association = channel
        .add_association(
            EndpointAddress::try_from(1024u16).expect("invalid endpoint address"),
            association_config,
            RefReadHandler::boxed(control_station_state),
            Box::new(RefAssociationHandler),
            Box::new(RefAssociationInformation),
        )
        .await;

    tracing::info!(
        "Control station configured: DNP3 address={}, outstation host={}",
        control_station_dnp3_address,
        outstation_host
    );

    // Enable communications
    channel
        .enable()
        .await
        .expect("Could not enable communication channel.");

    association.expect("Could not create association with outstation.")
}
