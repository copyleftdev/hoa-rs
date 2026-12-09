//! Derived from the pinned `a2a.proto` service and `specs/a2a/operations.toml` by
//! `tools/a2a_schema.py`. Do not edit; run `make fixtures`.

use super::{Capability, Operation, Reply};

/// Every RPC of the pinned `A2AService`, in proto order.
pub const OPERATIONS: &[Operation] = &[
    Operation { rpc: "SendMessage", jsonrpc: "SendMessage", http_method: "POST", http_path: "/message:send", request: "SendMessageRequest", reply: Reply::Message("SendMessageResponse"), capability: Capability::None, phase: "P0" },
    Operation { rpc: "SendStreamingMessage", jsonrpc: "SendStreamingMessage", http_method: "POST", http_path: "/message:stream", request: "SendMessageRequest", reply: Reply::Stream("StreamResponse"), capability: Capability::Streaming, phase: "P0" },
    Operation { rpc: "GetTask", jsonrpc: "GetTask", http_method: "GET", http_path: "/tasks/{id}", request: "GetTaskRequest", reply: Reply::Message("Task"), capability: Capability::None, phase: "P0" },
    Operation { rpc: "ListTasks", jsonrpc: "ListTasks", http_method: "GET", http_path: "/tasks", request: "ListTasksRequest", reply: Reply::Message("ListTasksResponse"), capability: Capability::None, phase: "P0" },
    Operation { rpc: "CancelTask", jsonrpc: "CancelTask", http_method: "POST", http_path: "/tasks/{id}:cancel", request: "CancelTaskRequest", reply: Reply::Message("Task"), capability: Capability::None, phase: "P0" },
    Operation { rpc: "SubscribeToTask", jsonrpc: "SubscribeToTask", http_method: "POST", http_path: "/tasks/{id}:subscribe", request: "SubscribeToTaskRequest", reply: Reply::Stream("StreamResponse"), capability: Capability::Streaming, phase: "P0" },
    Operation { rpc: "CreateTaskPushNotificationConfig", jsonrpc: "CreateTaskPushNotificationConfig", http_method: "POST", http_path: "/tasks/{id}/pushNotificationConfigs", request: "TaskPushNotificationConfig", reply: Reply::Message("TaskPushNotificationConfig"), capability: Capability::PushNotifications, phase: "P0" },
    Operation { rpc: "GetTaskPushNotificationConfig", jsonrpc: "GetTaskPushNotificationConfig", http_method: "GET", http_path: "/tasks/{id}/pushNotificationConfigs/{configId}", request: "GetTaskPushNotificationConfigRequest", reply: Reply::Message("TaskPushNotificationConfig"), capability: Capability::PushNotifications, phase: "P0" },
    Operation { rpc: "ListTaskPushNotificationConfigs", jsonrpc: "ListTaskPushNotificationConfigs", http_method: "GET", http_path: "/tasks/{id}/pushNotificationConfigs", request: "ListTaskPushNotificationConfigsRequest", reply: Reply::Message("ListTaskPushNotificationConfigsResponse"), capability: Capability::PushNotifications, phase: "P0" },
    Operation { rpc: "GetExtendedAgentCard", jsonrpc: "GetExtendedAgentCard", http_method: "GET", http_path: "/extendedAgentCard", request: "GetExtendedAgentCardRequest", reply: Reply::Message("AgentCard"), capability: Capability::ExtendedAgentCard, phase: "P0" },
    Operation { rpc: "DeleteTaskPushNotificationConfig", jsonrpc: "DeleteTaskPushNotificationConfig", http_method: "DELETE", http_path: "/tasks/{id}/pushNotificationConfigs/{configId}", request: "DeleteTaskPushNotificationConfigRequest", reply: Reply::Empty, capability: Capability::PushNotifications, phase: "P0" },
];
