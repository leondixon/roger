use super::{json_body, Ack};
use crate::*;

api_commands! { HubCommand, HubReply;
    read Info {} Get "/api/hub" => HubInfo, "load this machine's name";
    write Setup { body: HubSetup } Post "/api/hub/setup", json_body(body) => HubInfo, "set this machine up as a hub";
    write StopSetup {} Delete "/api/hub/setup" => HubInfo, "stop being a hub";
    read Workers {} Get "/api/hub/workers" => HubWorkersResponse, "load the hub's workers";
    write OpenPhoneApp {} Post "/api/hub/phone-app" => PhoneApp, "serve the phone app";
    read Devices {} Get "/api/hub/devices" => DevicesResponse, "load the hub's devices";
    write PairMac {} Post "/api/hub/devices/pairings" => PairingCodeResponse, "make a code to pair a Mac";
    read UpdateStatus {} Get "/api/hub/update" => HubUpdateStatus, "load the hub's update status";
    write Update { action: HubUpdateAction } Post "/api/hub/update", json_body(&HubUpdateAsk { action: *action }) => HubUpdateStatus, "update the hub";
    write FollowMain { follow_main: bool } Put "/api/hub/update", json_body(&HubUpdateSettings { follow_main: *follow_main }) => HubUpdateStatus, "change whether the hub follows main";
    write SetProjectWork { no_project_work: bool } Put "/api/hub/project-work", json_body(&HubProjectWorkReq { no_project_work: *no_project_work }) => HubInfo, "change whether the hub accepts project work";
    write RevokeDevice { id: String } Delete route!("/api/hub/devices/{}", id) => Ack, "revoke the device";
}
