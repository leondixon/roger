use crate::*;

api_commands! { HubCommand, HubReply;
    read Info {} Get "/api/hub" => HubInfo, "load this machine's name";
    read Workers {} Get "/api/hub/workers" => HubWorkersResponse, "load the hub's workers";
    write OpenPhoneApp {} Post "/api/hub/phone-app" => PhoneApp, "serve the phone app";
}
