use super::{json_body, Ack};
use crate::*;
use serde_json::json;

api_commands! { RunCommand, RunReply;
    read Targets { task_id: String } Get route!("/api/orchestrator/tasks/{}/run-targets", task_id) => TaskRunTargetsResponse, "load the run commands";
    read Current { task_id: String } Get route!("/api/orchestrator/tasks/{}/run-test", task_id) => TaskTestRunResponse, "load the test run";
    write Start { task_id: String, body: StartTaskTestRunBody } Post route!("/api/orchestrator/tasks/{}/run-test", task_id), json_body(body) => StartTaskTestRunResponse, "start the test run";
    write Stop { task_id: String, run_id: Option<String> } Delete match run_id { Some(run) => route!("/api/orchestrator/tasks/{}/run-test/{}", task_id, run), None => route!("/api/orchestrator/tasks/{}/run-test", task_id) } => StoppedResponse, "stop the test run";
    read TerminalBuffer { id: String } Get route!("/api/terminals/{}/buffer", id) => TerminalBufferResponse, "load the terminal";
    write TerminalInput { id: String, data: String } Post route!("/api/terminals/{}/input", id), json_body(&json!({ "data": data })) => Ack, "type in the terminal";
    write ResizeTerminal { id: String, cols: u16, rows: u16 } Post route!("/api/terminals/{}/resize", id), json_body(&json!({ "cols": cols, "rows": rows })) => Ack, "resize the terminal";
    write DeleteTerminal { id: String } Delete route!("/api/terminals/{}", id) => Ack, "close the terminal";
    read ListTerminalCards {} Get "/api/terminal-cards" => Vec<TerminalCard>, "load terminal cards";
    write CreateTerminalCard { body: CreateTerminalCardReq } Post "/api/terminal-cards", json_body(body) => TerminalCard, "open a terminal";
    write StartTerminalCard { id: String, body: StartTerminalCardReq } Post route!("/api/terminal-cards/{}/start", id), json_body(body) => TerminalCard, "start the terminal";
    write EndTerminalCard { id: String } Post route!("/api/terminal-cards/{}/end", id) => TerminalCard, "end the terminal";
    write CloseTerminalCard { id: String, body: CloseTerminalCardReq } Post route!("/api/terminal-cards/{}/close", id), json_body(body) => Ack, "close the terminal card";
    write HandOverTerminalEnv { id: String, body: HandOverTerminalEnvReq } Post route!("/api/terminal-cards/{}/handover-env", id), json_body(body) => TerminalCard, "share the session key";
    write RenameTerminalCard { id: String, body: RenameTerminalCardReq } Post route!("/api/terminal-cards/{}/rename", id), json_body(body) => TerminalCard, "rename the terminal";
    write InstallMachineTool { machine: String, tool: ToolId, body: InstallToolReq } Post route!("/api/machines/{}/tools/{}/install", machine, tool.slug()), json_body(body) => TerminalCard, "install the tool";
    read ListSandboxes {} Get "/api/sandboxes" => SandboxListResponse, "load previews";
    write CreateSandbox { artifact_id: String } Post "/api/sandboxes", json_body(&json!({ "artifact_id": artifact_id })) => Sandbox, "start the live preview";
    read GetSandbox { id: String } Get route!("/api/sandboxes/{}", id) => Sandbox, "load the live preview";
    write ResetSandbox { id: String } Post route!("/api/sandboxes/{}/reset", id) => Sandbox, "reset the live preview";
    write HeartbeatSandbox { id: String } Post route!("/api/sandboxes/{}/heartbeat", id) => Ack, "keep the live preview running";
    write DeleteSandbox { id: String } Delete route!("/api/sandboxes/{}", id) => Ack, "stop the live preview";
    write ReseedSandbox {} Post "/api/sandbox/reseed" => ReseedSandboxResponse, "reset the sandbox data";
}
