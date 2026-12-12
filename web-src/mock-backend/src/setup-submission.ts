/**
 * @file Setup submission application for the mock backend: the per-field
 * mutation the real handler performs, split out so `state.ts` stays a
 * readable size.
 */

import type {
  EndpointFieldInfo,
  EndpointOperations,
  SecretFieldInfo,
  SetupOutcomeInfo,
} from "../../axinite/src/lib/api/contracts";

import { isNonBlankString } from "./state-helpers";

/**
 * Apply submitted secret values, recording one outcome per declared secret.
 *
 * A blank value keeps the stored one, matching the real handler.
 */
export function applySecretSubmission(
  fields: SecretFieldInfo[],
  secrets: Record<string, string>,
  outcomes: SetupOutcomeInfo[]
): SecretFieldInfo[] {
  return fields.map((field) => {
    // Only a submitted key produces an outcome, matching the planner, which
    // emits no effect for an absent secret.
    if (!Object.hasOwn(secrets, field.name)) {
      return field;
    }
    const written = isNonBlankString(secrets[field.name]);
    outcomes.push({
      field: field.name,
      kind: "secret",
      outcome: written ? "stored" : "kept",
    });
    return { ...field, provided: field.provided || written };
  });
}

/**
 * Apply submitted endpoint operations, recording one outcome per submitted
 * operation. An endpoint with no operation is unchanged and records no
 * outcome, matching the production planner, which emits effects only for
 * submitted operations. Clearing wins over a replacement for the same name.
 */
export function applyEndpointSubmission(
  fields: EndpointFieldInfo[],
  operations: EndpointOperations,
  outcomes: SetupOutcomeInfo[]
): EndpointFieldInfo[] {
  // A name present in both `set` and `clear` is rejected by the route before
  // this runs, matching production's duplicate-operation rejection.
  const set = operations.set ?? {};
  const clear = new Set(operations.clear);
  return fields.map((field) => {
    if (clear.has(field.name)) {
      outcomes.push({
        field: field.name,
        kind: "endpoint",
        outcome: "cleared",
      });
      return { ...field, state: "missing" as const };
    }
    if (isNonBlankString(set[field.name])) {
      outcomes.push({
        field: field.name,
        kind: "endpoint",
        outcome: "stored",
      });
      return { ...field, state: "configured" as const };
    }
    return field;
  });
}

/**
 * The setup rejection response the Rust handler returns (HTTP 200).
 *
 * `readinessKnown` is true for a planner rejection whose snapshot was read and
 * false for a malformed request that never loaded one.
 */
export function setupRejection(category: string, readinessKnown: boolean) {
  return {
    success: false,
    message: `Setup rejected: ${category}`,
    activated: false,
    readiness_known: readinessKnown,
    ready: false,
    category,
    outcomes: [],
    endpoints: [],
    blockers: [],
  };
}

/**
 * The planner rejection category for one submitted endpoint URL.
 *
 * The mock enforces the policy shape a browser test can observe — HTTPS,
 * no credentials, query, or fragment — without duplicating the full offline
 * address classifier, which the Rust unit tests own.
 */
export function endpointUrlRejection(value: string): string | undefined {
  const syntax = urlSyntaxRejection(value);
  if (syntax) {
    return syntax;
  }
  // URL strips a bare `?` or `#`; the planner still rejects the delimiter.
  if (value.includes("?")) {
    return "endpoint_query_not_allowed";
  }
  if (value.includes("#")) {
    return "endpoint_fragment_not_allowed";
  }
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return value.includes("://") ? "endpoint_malformed" : "endpoint_not_absolute";
  }
  return parsedUrlRejection(url);
}

/** Reject empty values and characters the planner forbids before parsing. */
function urlSyntaxRejection(value: string): string | undefined {
  if (value.trim() === "") {
    return "endpoint_empty";
  }
  if ([...value].some((character) => /\s/.test(character) || character === "\\")) {
    return "endpoint_invalid_character";
  }
  return undefined;
}

/** Reject the URL components the planner forbids. */
function parsedUrlRejection(url: URL): string | undefined {
  if (url.protocol !== "https:") {
    return "endpoint_insecure_scheme";
  }
  if (url.hostname === "") {
    return "endpoint_missing_host";
  }
  if (url.username !== "" || url.password !== "") {
    return "endpoint_credentials_not_allowed";
  }
  if (url.search !== "") {
    return "endpoint_query_not_allowed";
  }
  if (url.hash !== "") {
    return "endpoint_fragment_not_allowed";
  }
  return undefined;
}
