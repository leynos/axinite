/**
 * @file TypeScript shapes for the gateway's JSON and SSE payloads. The `lib/api/*`
 * wrappers, the components, and the mock backend all import these, so they
 * are the SPA's statement of the wire contract with the Rust gateway.
 */

import type { JsonObject, JsonValue } from "@/lib/api/json-value";

export type Identifier = string;

export type GatewayStatusResponse = {
  version: string;
  sse_connections: number;
  ws_connections: number;
  total_connections: number;
  uptime_secs: number;
  restart_enabled: boolean;
  daily_cost?: string;
  actions_this_hour?: number;
  model_usage?: ModelUsageEntry[];
};

export type ModelUsageEntry = {
  model: string;
  input_tokens: number;
  output_tokens: number;
  cost: string;
};

/** Flat resolved gateway map; consumers select the flags their build understands. */
export type FeatureFlagsResponse = Record<string, boolean>;

export type GatewayStatus = {
  label: string;
  detail: string;
};

export type ImageData = {
  media_type: string;
  data: string;
};

export type SendMessageRequest = {
  content: string;
  thread_id?: string | null;
  timezone?: string | null;
  images: ImageData[];
};

export type SendMessageResponse = {
  message_id: Identifier;
  status: string;
};

export type ThreadInfo = {
  id: Identifier;
  state: string;
  turn_count: number;
  created_at: string;
  updated_at: string;
  title?: string;
  thread_type?: string;
  channel?: string;
};

export type ThreadListResponse = {
  assistant_thread: ThreadInfo | null;
  threads: ThreadInfo[];
  active_thread: Identifier | null;
};

export type ToolCallInfo = {
  name: string;
  has_result: boolean;
  has_error: boolean;
  result_preview?: string;
  error?: string;
};

export type TurnInfo = {
  turn_number: number;
  user_input: string;
  response: string | null;
  state: string;
  started_at: string;
  completed_at: string | null;
  tool_calls: ToolCallInfo[];
};

export type PendingApprovalInfo = {
  request_id: string;
  tool_name: string;
  description: string;
  parameters: string;
};

export type HistoryResponse = {
  thread_id: Identifier;
  turns: TurnInfo[];
  has_more: boolean;
  oldest_timestamp?: string;
  pending_approval?: PendingApprovalInfo;
};

export type ApprovalRequest = {
  request_id: string;
  action: string;
  thread_id?: string | null;
};

export type ChatSseEvent =
  | {
      type: "response";
      content: string;
      thread_id: string;
    }
  | {
      type: "thinking";
      message: string;
      thread_id?: string;
    }
  | {
      type: "tool_started";
      name: string;
      thread_id?: string;
    }
  | {
      type: "tool_completed";
      name: string;
      success: boolean;
      error?: string;
      parameters?: string;
      thread_id?: string;
    }
  | {
      type: "tool_result";
      name: string;
      preview: string;
      thread_id?: string;
    }
  | {
      type: "stream_chunk";
      content: string;
      thread_id?: string;
    }
  | {
      type: "status";
      message: string;
      thread_id?: string;
    }
  | {
      type: "approval_needed";
      request_id: string;
      tool_name: string;
      description: string;
      parameters: string;
      thread_id?: string;
    }
  | {
      type: "auth_required";
      extension_name: string;
      instructions?: string;
      auth_url?: string;
      setup_url?: string;
    }
  | {
      type: "auth_completed";
      extension_name: string;
      success: boolean;
      message: string;
    }
  | {
      type: "error";
      message: string;
      thread_id?: string;
    }
  | {
      type: "heartbeat";
    }
  | {
      type: "extension_status";
      extension_name: string;
      status: string;
      message?: string;
    }
  | {
      type: "job_started";
      job_id: string;
      title: string;
      browse_url: string;
    }
  | {
      type: "job_message";
      job_id: string;
      role: string;
      content: string;
    }
  | {
      type: "job_tool_use";
      job_id: string;
      tool_name: string;
      input: JsonValue;
    }
  | {
      type: "job_tool_result";
      job_id: string;
      tool_name: string;
      output: string;
    }
  | {
      type: "job_status";
      job_id: string;
      message: string;
    }
  | {
      type: "job_result";
      job_id: string;
      status: string;
      session_id?: string;
    }
  | {
      type: "image_generated";
      data_url: string;
      path?: string;
      thread_id?: string;
    };

export type MemoryTreeResponse = {
  entries: TreeEntry[];
};

export type TreeEntry = {
  path: string;
  is_dir: boolean;
};

export type MemoryListResponse = {
  path: string;
  entries: ListEntry[];
};

export type ListEntry = {
  name: string;
  path: string;
  is_dir: boolean;
  updated_at: string | null;
};

export type MemoryReadResponse = {
  path: string;
  content: string;
  updated_at: string | null;
};

export type MemoryWriteRequest = {
  path: string;
  content: string;
};

export type MemoryWriteResponse = {
  path: string;
  status: string;
};

export type MemorySearchRequest = {
  query: string;
  limit?: number;
};

export type MemorySearchResponse = {
  results: SearchHit[];
};

export type SearchHit = {
  path: string;
  content: string;
  score: number;
};

export type JobInfo = {
  id: Identifier;
  title: string;
  state: string;
  user_id: string;
  created_at: string;
  started_at: string | null;
};

export type JobListResponse = {
  jobs: JobInfo[];
};

export type JobSummaryResponse = {
  total: number;
  pending: number;
  in_progress: number;
  completed: number;
  failed: number;
  stuck: number;
};

export type TransitionInfo = {
  from: string;
  to: string;
  timestamp: string;
  reason: string | null;
};

export type JobDetailResponse = {
  id: Identifier;
  title: string;
  description: string;
  state: string;
  user_id: string;
  created_at: string;
  started_at: string | null;
  completed_at: string | null;
  elapsed_secs: number | null;
  project_dir?: string;
  browse_url?: string;
  job_mode?: string;
  transitions: TransitionInfo[];
  can_restart: boolean;
  can_prompt: boolean;
  job_kind?: string;
};

export type JobEventInfo = {
  id: Identifier;
  level: "info" | "warn" | "error";
  message: string;
  timestamp: string;
};

export type JobEventsResponse = {
  events: JobEventInfo[];
  // The daemon's paginated history carries these; the mock omits them, so they
  // are optional here to stay additive against both contracts.
  job_id?: Identifier;
  next_before_id?: Identifier | null;
};

/**
 * A single row in the merged jobs activity feed. Persisted rows come from
 * `fetchJobEvents` and carry a stable `id`; live rows are mapped from the
 * global chat SSE stream's `job_*` events and receive a synthetic key.
 */
export type JobActivityRow = {
  key: string;
  kind: "log" | "message" | "tool_use" | "tool_result" | "status" | "result";
  level?: string;
  message: string;
  timestamp: string | null;
};

export type ProjectFileEntry = {
  name: string;
  path: string;
  is_dir: boolean;
};

export type ProjectFilesResponse = {
  entries: ProjectFileEntry[];
};

export type ProjectFileReadResponse = {
  path: string;
  content: string;
};

export type JobPromptRequest = {
  content: string;
  done?: boolean;
};

export type ActionResponse = {
  success: boolean;
  message: string;
  auth_url?: string;
  awaiting_token?: boolean;
  instructions?: string;
  activated?: boolean;
};

export type RoutineInfo = {
  id: Identifier;
  name: string;
  description: string;
  enabled: boolean;
  trigger_type: string;
  trigger_summary: string;
  action_type: string;
  last_run_at: string | null;
  next_fire_at: string | null;
  run_count: number;
  consecutive_failures: number;
  status: string;
};

export type RoutineListResponse = {
  routines: RoutineInfo[];
};

export type RoutineSummaryResponse = {
  total: number;
  enabled: number;
  disabled: number;
  failing: number;
  runs_today: number;
};

export type RoutineRunInfo = {
  id: Identifier;
  trigger_type: string;
  started_at: string;
  completed_at: string | null;
  status: string;
  result_summary: string | null;
  tokens_used: number | null;
  job_id: Identifier | null;
};

export type RoutineDetailResponse = {
  id: Identifier;
  name: string;
  description: string;
  enabled: boolean;
  trigger: JsonObject;
  action: JsonObject;
  guardrails: JsonObject;
  notify: JsonObject;
  last_run_at: string | null;
  next_fire_at: string | null;
  run_count: number;
  consecutive_failures: number;
  created_at: string;
  recent_runs: RoutineRunInfo[];
};

export type RoutineRunsResponse = {
  runs: RoutineRunInfo[];
};

export type ToggleRequest = {
  enabled?: boolean;
};

export type ExtensionInfo = {
  name: string;
  display_name?: string;
  kind: string;
  description?: string;
  url?: string;
  authenticated: boolean;
  active: boolean;
  tools: string[];
  needs_setup: boolean;
  has_auth: boolean;
  activation_status?: string;
  activation_error?: string;
  version?: string;
};

export type ExtensionListResponse = {
  extensions: ExtensionInfo[];
};

export type ToolInfo = {
  name: string;
  description: string;
};

export type ToolListResponse = {
  tools: ToolInfo[];
};

export type InstallExtensionRequest = {
  name: string;
  url?: string | null;
  kind?: string | null;
};

export type ExtensionSetupResponse = {
  name: string;
  kind: string;
  secrets: SecretFieldInfo[];
  endpoints: EndpointFieldInfo[];
  ready: boolean;
  blockers: SetupBlockerInfo[];
};

export type SecretFieldInfo = {
  name: string;
  prompt: string;
  optional: boolean;
  provided: boolean;
  auto_generate: boolean;
};

export type EndpointFieldState = "missing" | "configured" | "stale" | "corrupt";

export type EndpointFieldInfo = {
  name: string;
  kind: string;
  prompt: string;
  optional: boolean;
  state: EndpointFieldState;
};

export type SetupBlockerInfo = {
  field: string;
  kind: "secret" | "endpoint";
  reason: "missing" | "stale" | "corrupt";
};

export type EndpointOperations = {
  set?: Record<string, string>;
  clear?: string[];
};

export type ExtensionSetupRequest = {
  secrets: Record<string, string>;
  endpoints?: EndpointOperations;
};

export type SetupOutcomeInfo = {
  field: string;
  kind: "secret" | "endpoint";
  outcome:
    | "stored"
    | "kept"
    | "cleared"
    | "failed"
    | "indeterminate"
    | "skipped";
};

export type ExtensionSetupSubmitResponse = {
  success: boolean;
  message: string;
  activated: boolean;
  auth_url?: string;
  category?: string;
  /** Whether `ready` was computed from a readable store. */
  readiness_known: boolean;
  ready: boolean;
  outcomes: SetupOutcomeInfo[];
  endpoints: EndpointFieldInfo[];
  blockers: SetupBlockerInfo[];
};

export type RegistryEntryInfo = {
  name: string;
  display_name: string;
  kind: string;
  description: string;
  keywords: string[];
  installed: boolean;
  version?: string;
};

export type RegistrySearchResponse = {
  entries: RegistryEntryInfo[];
};

export type SkillInfo = {
  name: string;
  description: string;
  version: string;
  trust: string;
  source: string;
  keywords: string[];
};

export type SkillListResponse = {
  skills: SkillInfo[];
  count: number;
};

export type SkillSearchRequest = {
  query: string;
};

export type CatalogueSkillEntry = {
  slug: string;
  name: string;
  description: string;
  version: string;
  score: number;
  updatedAt: string;
  stars: number;
  downloads: number;
  owner: string;
  keywords: string[];
};

export type SkillSearchResponse = {
  catalog: CatalogueSkillEntry[];
  installed: SkillInfo[];
  registry_url: string;
  catalog_error?: string;
};

export type SkillInstallRequest = {
  name: string;
  slug?: string | null;
  url?: string | null;
  content?: string | null;
};

export type LogEntry = {
  level: "trace" | "debug" | "info" | "warn" | "error";
  timestamp: string;
  message: string;
  target: string;
};

export type LogLevelResponse = {
  level: string;
};

export type LogLevelRequest = {
  level: string;
};

export type PairingRequestInfo = {
  code: string;
  sender_id: string;
  meta?: unknown;
  created_at: string;
};

export type PairingListResponse = {
  channel: string;
  requests: PairingRequestInfo[];
};

export type PairingApproveRequest = {
  code: string;
};

export type AuthTokenRequest = {
  extension_name: string;
  token: string;
};

export type AuthCancelRequest = {
  extension_name: string;
};
