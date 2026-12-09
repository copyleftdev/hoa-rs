//! Derived from the pinned `a2a.proto` by the development tooling. Do not edit;
//! it is regenerated from the proto.

use super::{Enum, Field, Kind, Label, Message};

/// Every enum of the pinned proto, with its value names.
pub const ENUMS: &[Enum] = &[
    Enum { name: "Role", values: &["ROLE_UNSPECIFIED", "ROLE_USER", "ROLE_AGENT"] },
    Enum { name: "TaskState", values: &["TASK_STATE_UNSPECIFIED", "TASK_STATE_SUBMITTED", "TASK_STATE_WORKING", "TASK_STATE_COMPLETED", "TASK_STATE_FAILED", "TASK_STATE_CANCELED", "TASK_STATE_INPUT_REQUIRED", "TASK_STATE_REJECTED", "TASK_STATE_AUTH_REQUIRED"] },
];

/// Every message of the pinned proto, with its fields in proto order.
pub const MESSAGES: &[Message] = &[
    Message { name: "APIKeySecurityScheme", fields: &[
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "location", json: "location", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "name", json: "name", kind: Kind::String, label: Label::Single, required: true, oneof: None },
    ] },
    Message { name: "AgentCapabilities", fields: &[
        Field { name: "streaming", json: "streaming", kind: Kind::Bool, label: Label::Optional, required: false, oneof: None },
        Field { name: "push_notifications", json: "pushNotifications", kind: Kind::Bool, label: Label::Optional, required: false, oneof: None },
        Field { name: "extensions", json: "extensions", kind: Kind::Message("AgentExtension"), label: Label::Repeated, required: false, oneof: None },
        Field { name: "extended_agent_card", json: "extendedAgentCard", kind: Kind::Bool, label: Label::Optional, required: false, oneof: None },
    ] },
    Message { name: "AgentCard", fields: &[
        Field { name: "name", json: "name", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "supported_interfaces", json: "supportedInterfaces", kind: Kind::Message("AgentInterface"), label: Label::Repeated, required: true, oneof: None },
        Field { name: "provider", json: "provider", kind: Kind::Message("AgentProvider"), label: Label::Single, required: false, oneof: None },
        Field { name: "version", json: "version", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "documentation_url", json: "documentationUrl", kind: Kind::String, label: Label::Optional, required: false, oneof: None },
        Field { name: "capabilities", json: "capabilities", kind: Kind::Message("AgentCapabilities"), label: Label::Single, required: true, oneof: None },
        Field { name: "security_schemes", json: "securitySchemes", kind: Kind::Message("SecurityScheme"), label: Label::Map, required: false, oneof: None },
        Field { name: "security_requirements", json: "securityRequirements", kind: Kind::Message("SecurityRequirement"), label: Label::Repeated, required: false, oneof: None },
        Field { name: "default_input_modes", json: "defaultInputModes", kind: Kind::String, label: Label::Repeated, required: true, oneof: None },
        Field { name: "default_output_modes", json: "defaultOutputModes", kind: Kind::String, label: Label::Repeated, required: true, oneof: None },
        Field { name: "skills", json: "skills", kind: Kind::Message("AgentSkill"), label: Label::Repeated, required: true, oneof: None },
        Field { name: "signatures", json: "signatures", kind: Kind::Message("AgentCardSignature"), label: Label::Repeated, required: false, oneof: None },
        Field { name: "icon_url", json: "iconUrl", kind: Kind::String, label: Label::Optional, required: false, oneof: None },
    ] },
    Message { name: "AgentCardSignature", fields: &[
        Field { name: "protected", json: "protected", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "signature", json: "signature", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "header", json: "header", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "AgentExtension", fields: &[
        Field { name: "uri", json: "uri", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "required", json: "required", kind: Kind::Bool, label: Label::Single, required: false, oneof: None },
        Field { name: "params", json: "params", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "AgentInterface", fields: &[
        Field { name: "url", json: "url", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "protocol_binding", json: "protocolBinding", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "protocol_version", json: "protocolVersion", kind: Kind::String, label: Label::Single, required: true, oneof: None },
    ] },
    Message { name: "AgentProvider", fields: &[
        Field { name: "url", json: "url", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "organization", json: "organization", kind: Kind::String, label: Label::Single, required: true, oneof: None },
    ] },
    Message { name: "AgentSkill", fields: &[
        Field { name: "id", json: "id", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "name", json: "name", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "tags", json: "tags", kind: Kind::String, label: Label::Repeated, required: true, oneof: None },
        Field { name: "examples", json: "examples", kind: Kind::String, label: Label::Repeated, required: false, oneof: None },
        Field { name: "input_modes", json: "inputModes", kind: Kind::String, label: Label::Repeated, required: false, oneof: None },
        Field { name: "output_modes", json: "outputModes", kind: Kind::String, label: Label::Repeated, required: false, oneof: None },
        Field { name: "security_requirements", json: "securityRequirements", kind: Kind::Message("SecurityRequirement"), label: Label::Repeated, required: false, oneof: None },
    ] },
    Message { name: "Artifact", fields: &[
        Field { name: "artifact_id", json: "artifactId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "name", json: "name", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "parts", json: "parts", kind: Kind::Message("Part"), label: Label::Repeated, required: true, oneof: None },
        Field { name: "metadata", json: "metadata", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
        Field { name: "extensions", json: "extensions", kind: Kind::String, label: Label::Repeated, required: false, oneof: None },
    ] },
    Message { name: "AuthenticationInfo", fields: &[
        Field { name: "scheme", json: "scheme", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "credentials", json: "credentials", kind: Kind::String, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "AuthorizationCodeOAuthFlow", fields: &[
        Field { name: "authorization_url", json: "authorizationUrl", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "token_url", json: "tokenUrl", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "refresh_url", json: "refreshUrl", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "scopes", json: "scopes", kind: Kind::String, label: Label::Map, required: true, oneof: None },
        Field { name: "pkce_required", json: "pkceRequired", kind: Kind::Bool, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "CancelTaskRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "id", json: "id", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "metadata", json: "metadata", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "ClientCredentialsOAuthFlow", fields: &[
        Field { name: "token_url", json: "tokenUrl", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "refresh_url", json: "refreshUrl", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "scopes", json: "scopes", kind: Kind::String, label: Label::Map, required: true, oneof: None },
    ] },
    Message { name: "DeleteTaskPushNotificationConfigRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "task_id", json: "taskId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "id", json: "id", kind: Kind::String, label: Label::Single, required: true, oneof: None },
    ] },
    Message { name: "DeviceCodeOAuthFlow", fields: &[
        Field { name: "device_authorization_url", json: "deviceAuthorizationUrl", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "token_url", json: "tokenUrl", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "refresh_url", json: "refreshUrl", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "scopes", json: "scopes", kind: Kind::String, label: Label::Map, required: true, oneof: None },
    ] },
    Message { name: "GetExtendedAgentCardRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "GetTaskPushNotificationConfigRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "task_id", json: "taskId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "id", json: "id", kind: Kind::String, label: Label::Single, required: true, oneof: None },
    ] },
    Message { name: "GetTaskRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "id", json: "id", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "history_length", json: "historyLength", kind: Kind::Int32, label: Label::Optional, required: false, oneof: None },
    ] },
    Message { name: "HTTPAuthSecurityScheme", fields: &[
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "scheme", json: "scheme", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "bearer_format", json: "bearerFormat", kind: Kind::String, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "ImplicitOAuthFlow", fields: &[
        Field { name: "authorization_url", json: "authorizationUrl", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "refresh_url", json: "refreshUrl", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "scopes", json: "scopes", kind: Kind::String, label: Label::Map, required: false, oneof: None },
    ] },
    Message { name: "ListTaskPushNotificationConfigsRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "task_id", json: "taskId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "page_size", json: "pageSize", kind: Kind::Int32, label: Label::Single, required: false, oneof: None },
        Field { name: "page_token", json: "pageToken", kind: Kind::String, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "ListTaskPushNotificationConfigsResponse", fields: &[
        Field { name: "configs", json: "configs", kind: Kind::Message("TaskPushNotificationConfig"), label: Label::Repeated, required: false, oneof: None },
        Field { name: "next_page_token", json: "nextPageToken", kind: Kind::String, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "ListTasksRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "context_id", json: "contextId", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "status", json: "status", kind: Kind::Enum("TaskState"), label: Label::Single, required: false, oneof: None },
        Field { name: "page_size", json: "pageSize", kind: Kind::Int32, label: Label::Optional, required: false, oneof: None },
        Field { name: "page_token", json: "pageToken", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "history_length", json: "historyLength", kind: Kind::Int32, label: Label::Optional, required: false, oneof: None },
        Field { name: "status_timestamp_after", json: "statusTimestampAfter", kind: Kind::Timestamp, label: Label::Single, required: false, oneof: None },
        Field { name: "include_artifacts", json: "includeArtifacts", kind: Kind::Bool, label: Label::Optional, required: false, oneof: None },
    ] },
    Message { name: "ListTasksResponse", fields: &[
        Field { name: "tasks", json: "tasks", kind: Kind::Message("Task"), label: Label::Repeated, required: true, oneof: None },
        Field { name: "next_page_token", json: "nextPageToken", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "page_size", json: "pageSize", kind: Kind::Int32, label: Label::Single, required: true, oneof: None },
        Field { name: "total_size", json: "totalSize", kind: Kind::Int32, label: Label::Single, required: true, oneof: None },
    ] },
    Message { name: "Message", fields: &[
        Field { name: "message_id", json: "messageId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "context_id", json: "contextId", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "task_id", json: "taskId", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "role", json: "role", kind: Kind::Enum("Role"), label: Label::Single, required: true, oneof: None },
        Field { name: "parts", json: "parts", kind: Kind::Message("Part"), label: Label::Repeated, required: true, oneof: None },
        Field { name: "metadata", json: "metadata", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
        Field { name: "extensions", json: "extensions", kind: Kind::String, label: Label::Repeated, required: false, oneof: None },
        Field { name: "reference_task_ids", json: "referenceTaskIds", kind: Kind::String, label: Label::Repeated, required: false, oneof: None },
    ] },
    Message { name: "MutualTlsSecurityScheme", fields: &[
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "OAuth2SecurityScheme", fields: &[
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "flows", json: "flows", kind: Kind::Message("OAuthFlows"), label: Label::Single, required: true, oneof: None },
        Field { name: "oauth2_metadata_url", json: "oauth2MetadataUrl", kind: Kind::String, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "OAuthFlows", fields: &[
        Field { name: "authorization_code", json: "authorizationCode", kind: Kind::Message("AuthorizationCodeOAuthFlow"), label: Label::Single, required: false, oneof: Some("flow") },
        Field { name: "client_credentials", json: "clientCredentials", kind: Kind::Message("ClientCredentialsOAuthFlow"), label: Label::Single, required: false, oneof: Some("flow") },
        Field { name: "implicit", json: "implicit", kind: Kind::Message("ImplicitOAuthFlow"), label: Label::Single, required: false, oneof: Some("flow") },
        Field { name: "password", json: "password", kind: Kind::Message("PasswordOAuthFlow"), label: Label::Single, required: false, oneof: Some("flow") },
        Field { name: "device_code", json: "deviceCode", kind: Kind::Message("DeviceCodeOAuthFlow"), label: Label::Single, required: false, oneof: Some("flow") },
    ] },
    Message { name: "OpenIdConnectSecurityScheme", fields: &[
        Field { name: "description", json: "description", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "open_id_connect_url", json: "openIdConnectUrl", kind: Kind::String, label: Label::Single, required: true, oneof: None },
    ] },
    Message { name: "Part", fields: &[
        Field { name: "text", json: "text", kind: Kind::String, label: Label::Single, required: false, oneof: Some("content") },
        Field { name: "raw", json: "raw", kind: Kind::Bytes, label: Label::Single, required: false, oneof: Some("content") },
        Field { name: "url", json: "url", kind: Kind::String, label: Label::Single, required: false, oneof: Some("content") },
        Field { name: "data", json: "data", kind: Kind::Value, label: Label::Single, required: false, oneof: Some("content") },
        Field { name: "metadata", json: "metadata", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
        Field { name: "filename", json: "filename", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "media_type", json: "mediaType", kind: Kind::String, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "PasswordOAuthFlow", fields: &[
        Field { name: "token_url", json: "tokenUrl", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "refresh_url", json: "refreshUrl", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "scopes", json: "scopes", kind: Kind::String, label: Label::Map, required: false, oneof: None },
    ] },
    Message { name: "SecurityRequirement", fields: &[
        Field { name: "schemes", json: "schemes", kind: Kind::Message("StringList"), label: Label::Map, required: false, oneof: None },
    ] },
    Message { name: "SecurityScheme", fields: &[
        Field { name: "api_key_security_scheme", json: "apiKeySecurityScheme", kind: Kind::Message("APIKeySecurityScheme"), label: Label::Single, required: false, oneof: Some("scheme") },
        Field { name: "http_auth_security_scheme", json: "httpAuthSecurityScheme", kind: Kind::Message("HTTPAuthSecurityScheme"), label: Label::Single, required: false, oneof: Some("scheme") },
        Field { name: "oauth2_security_scheme", json: "oauth2SecurityScheme", kind: Kind::Message("OAuth2SecurityScheme"), label: Label::Single, required: false, oneof: Some("scheme") },
        Field { name: "open_id_connect_security_scheme", json: "openIdConnectSecurityScheme", kind: Kind::Message("OpenIdConnectSecurityScheme"), label: Label::Single, required: false, oneof: Some("scheme") },
        Field { name: "mtls_security_scheme", json: "mtlsSecurityScheme", kind: Kind::Message("MutualTlsSecurityScheme"), label: Label::Single, required: false, oneof: Some("scheme") },
    ] },
    Message { name: "SendMessageConfiguration", fields: &[
        Field { name: "accepted_output_modes", json: "acceptedOutputModes", kind: Kind::String, label: Label::Repeated, required: false, oneof: None },
        Field { name: "task_push_notification_config", json: "taskPushNotificationConfig", kind: Kind::Message("TaskPushNotificationConfig"), label: Label::Single, required: false, oneof: None },
        Field { name: "history_length", json: "historyLength", kind: Kind::Int32, label: Label::Optional, required: false, oneof: None },
        Field { name: "return_immediately", json: "returnImmediately", kind: Kind::Bool, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "SendMessageRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "message", json: "message", kind: Kind::Message("Message"), label: Label::Single, required: true, oneof: None },
        Field { name: "configuration", json: "configuration", kind: Kind::Message("SendMessageConfiguration"), label: Label::Single, required: false, oneof: None },
        Field { name: "metadata", json: "metadata", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "SendMessageResponse", fields: &[
        Field { name: "task", json: "task", kind: Kind::Message("Task"), label: Label::Single, required: false, oneof: Some("payload") },
        Field { name: "message", json: "message", kind: Kind::Message("Message"), label: Label::Single, required: false, oneof: Some("payload") },
    ] },
    Message { name: "StreamResponse", fields: &[
        Field { name: "task", json: "task", kind: Kind::Message("Task"), label: Label::Single, required: false, oneof: Some("payload") },
        Field { name: "message", json: "message", kind: Kind::Message("Message"), label: Label::Single, required: false, oneof: Some("payload") },
        Field { name: "status_update", json: "statusUpdate", kind: Kind::Message("TaskStatusUpdateEvent"), label: Label::Single, required: false, oneof: Some("payload") },
        Field { name: "artifact_update", json: "artifactUpdate", kind: Kind::Message("TaskArtifactUpdateEvent"), label: Label::Single, required: false, oneof: Some("payload") },
    ] },
    Message { name: "StringList", fields: &[
        Field { name: "list", json: "list", kind: Kind::String, label: Label::Repeated, required: false, oneof: None },
    ] },
    Message { name: "SubscribeToTaskRequest", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "id", json: "id", kind: Kind::String, label: Label::Single, required: true, oneof: None },
    ] },
    Message { name: "Task", fields: &[
        Field { name: "id", json: "id", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "context_id", json: "contextId", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "status", json: "status", kind: Kind::Message("TaskStatus"), label: Label::Single, required: true, oneof: None },
        Field { name: "artifacts", json: "artifacts", kind: Kind::Message("Artifact"), label: Label::Repeated, required: false, oneof: None },
        Field { name: "history", json: "history", kind: Kind::Message("Message"), label: Label::Repeated, required: false, oneof: None },
        Field { name: "metadata", json: "metadata", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "TaskArtifactUpdateEvent", fields: &[
        Field { name: "task_id", json: "taskId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "context_id", json: "contextId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "artifact", json: "artifact", kind: Kind::Message("Artifact"), label: Label::Single, required: true, oneof: None },
        Field { name: "append", json: "append", kind: Kind::Bool, label: Label::Single, required: false, oneof: None },
        Field { name: "last_chunk", json: "lastChunk", kind: Kind::Bool, label: Label::Single, required: false, oneof: None },
        Field { name: "metadata", json: "metadata", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "TaskPushNotificationConfig", fields: &[
        Field { name: "tenant", json: "tenant", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "id", json: "id", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "task_id", json: "taskId", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "url", json: "url", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "token", json: "token", kind: Kind::String, label: Label::Single, required: false, oneof: None },
        Field { name: "authentication", json: "authentication", kind: Kind::Message("AuthenticationInfo"), label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "TaskStatus", fields: &[
        Field { name: "state", json: "state", kind: Kind::Enum("TaskState"), label: Label::Single, required: true, oneof: None },
        Field { name: "message", json: "message", kind: Kind::Message("Message"), label: Label::Single, required: false, oneof: None },
        Field { name: "timestamp", json: "timestamp", kind: Kind::Timestamp, label: Label::Single, required: false, oneof: None },
    ] },
    Message { name: "TaskStatusUpdateEvent", fields: &[
        Field { name: "task_id", json: "taskId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "context_id", json: "contextId", kind: Kind::String, label: Label::Single, required: true, oneof: None },
        Field { name: "status", json: "status", kind: Kind::Message("TaskStatus"), label: Label::Single, required: true, oneof: None },
        Field { name: "metadata", json: "metadata", kind: Kind::Struct, label: Label::Single, required: false, oneof: None },
    ] },
];
