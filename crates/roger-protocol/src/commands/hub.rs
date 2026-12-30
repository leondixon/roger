use super::Ack;
use crate::*;

api_commands! { HubCommand, HubReply;
    read Info {} Get "/api/hub" => HubInfo, "load this machine's name";
    read Workers {} Get "/api/hub/workers" => HubWorkersResponse, "load the hub's workers";
    write OpenPhoneApp {} Post "/api/hub/phone-app" => PhoneApp, "serve the phone app";
    read Devices {} Get "/api/hub/devices" => DevicesResponse, "load the hub's devices";
    write PairMac {} Post "/api/hub/devices/pairings" => PairingCodeResponse, "make a code to pair a Mac";
    write RevokeDevice { id: String } Delete route!("/api/hub/devices/{}", id) => Ack, "revoke the device";
}
