/**
 * @file Setup panel for an installed extension: typed credential and
 * confidential endpoint fields, the submission draft's helpers, and the
 * save/cancel controls.
 *
 * The panel renders only declared names, prompts, and states; a stored
 * endpoint URL never reaches the browser. Submission maps are built with
 * `Object.fromEntries` so a declared name such as `__proto__` stays an own
 * property.
 */

import { For, Show } from "solid-js";
import type {
  EndpointFieldInfo,
  ExtensionSetupSubmitResponse,
  SecretFieldInfo,
  SetupOutcomeInfo,
} from "@/lib/api/contracts";

// Translation accessor mirroring the shape returned by `useI18n`. Kept local so
// this module does not depend on the preview's component scope.
export type TranslateFn = (
  key: string,
  options?: Record<string, string | number>
) => string;

/** One credential draft edit: which field, and its new text. */
export type SecretDraftChange = { name: string; value: string };

/** One endpoint draft edit: which field, and its new replacement URL. */
export type EndpointDraftChange = { name: string; value: string };

/** One endpoint clear toggle: which field, and whether it is cleared. */
export type EndpointClearChange = { name: string; checked: boolean };

type ConfigurePanelProps = {
  name: string;
  canSave: boolean;
  loaded: boolean;
  secrets: SecretFieldInfo[];
  secretValues: Record<string, string>;
  endpoints: EndpointFieldInfo[];
  endpointValues: Record<string, string>;
  endpointClears: Record<string, boolean>;
  resultMessage: string | undefined;
  t: TranslateFn;
  onSecretChange: (change: SecretDraftChange) => void;
  onEndpointChange: (change: EndpointDraftChange) => void;
  onEndpointClear: (change: EndpointClearChange) => void;
  onSave: () => void;
  onCancel: () => void;
};

/** Placeholder that tells the user what the stored endpoint state means. */
function endpointPlaceholder(field: EndpointFieldInfo, t: TranslateFn): string {
  if (field.state === "configured") {
    return t("extensions-setup-endpoint-replace-hint");
  }
  if (field.state === "stale" || field.state === "corrupt") {
    return t("extensions-setup-endpoint-attention");
  }
  return field.prompt;
}

/**
 * Endpoint replacements to submit: non-empty and not marked for clearing.
 *
 * Built with `Object.fromEntries` so a manifest-declared name such as
 * `__proto__` becomes an own data property instead of invoking the prototype
 * setter.
 */
export function endpointSetValues(
  values: Record<string, string>,
  clears: Record<string, boolean>
) {
  const set: Array<[string, string]> = [];
  for (const [name, value] of Object.entries(values)) {
    const trimmed = value.trim();
    if (trimmed.length > 0 && clears[name] !== true) {
      set.push([name, trimmed]);
    }
  }
  return Object.fromEntries(set);
}

/**
 * Describe a submission's result, naming per-field outcomes when they are not
 * all successful.
 *
 * The message never contains a submitted value; it names fields and outcomes
 * only, which is what a user needs to decide what to retry.
 */
export function outcomeSummary(
  result: ExtensionSetupSubmitResponse,
  t: TranslateFn
): string {
  const notable = result.outcomes.filter(
    (outcome) => outcome.outcome !== "stored" && outcome.outcome !== "cleared"
  );
  if (notable.length === 0) {
    return result.message;
  }
  const described = notable
    .map(
      (outcome) =>
        `${outcome.field}: ${t(`extensions-setup-outcome-${outcome.outcome}`)}`
    )
    .join(", ");
  return `${result.message} (${described})`;
}

/** Endpoint names marked for an explicit clear. */
export function clearedEndpointNames(
  clears: Record<string, boolean>
): string[] {
  return Object.entries(clears)
    .filter(([, cleared]) => cleared)
    .map(([name]) => name);
}

/**
 * Copy a draft map without the entries whose value still matches the
 * submission. Entries the user changed while the request was in flight are
 * kept.
 */
export function withoutSubmittedEntries<T>(
  current: Record<string, T>,
  submitted: Record<string, T>
) {
  const next = { ...current };
  for (const [key, value] of Object.entries(submitted)) {
    if (next[key] === value) {
      delete next[key];
    }
  }
  return next;
}

/** Field names whose outcome satisfies the predicate. */
export function collectOutcomeFields(
  outcomes: SetupOutcomeInfo[],
  predicate: (outcome: SetupOutcomeInfo) => boolean
) {
  const fields = new Set<string>();
  for (const outcome of outcomes) {
    if (predicate(outcome)) {
      fields.add(outcome.field);
    }
  }
  return fields;
}

/** Drop the submitted entries for the given fields when still unchanged. */
export function withoutSubmittedFields<T>(
  current: Record<string, T>,
  submitted: Record<string, T>,
  fields: Set<string>
) {
  const next = { ...current };
  for (const field of fields) {
    const value = submitted[field];
    if (value !== undefined && next[field] === value) {
      delete next[field];
    }
  }
  return next;
}

/** Drop the submitted clear flags for the given fields. */
export function withoutSubmittedClearsFor(
  current: Record<string, boolean>,
  submitted: Record<string, boolean>,
  fields: Set<string>
) {
  const next = { ...current };
  for (const field of fields) {
    if (submitted[field]) {
      delete next[field];
    }
  }
  return next;
}

/** Drop the submitted clear flags, keeping any toggled after submission. */
export function withoutSubmittedClears(
  current: Record<string, boolean>,
  submitted: Record<string, boolean>
) {
  const next = { ...current };
  for (const [key, cleared] of Object.entries(submitted)) {
    if (cleared) {
      delete next[key];
    }
  }
  return next;
}

type SecretFieldProps = {
  field: SecretFieldInfo;
  onSecretChange: (change: SecretDraftChange) => void;
  t: TranslateFn;
  values: Record<string, string>;
};

/** One masked credential input with its stored-value indicator. */
function SecretField(props: SecretFieldProps) {
  return (
    <div class="catalogue-form">
      <label class="catalogue-form__label" for={`setup-${props.field.name}`}>
        {props.field.prompt}
      </label>
      <div class="catalogue-form__row catalogue-form__row--indicator">
        <input
          autocomplete="new-password"
          class="catalogue-form__input"
          id={`setup-${props.field.name}`}
          onInput={(event) =>
            props.onSecretChange({
              name: props.field.name,
              value: event.currentTarget.value,
            })
          }
          placeholder={
            props.field.provided
              ? props.t("extensions-setup-provided-hint")
              : props.field.prompt
          }
          type="password"
          value={props.values[props.field.name] ?? ""}
        />
        <Show when={props.field.provided}>
          <span
            aria-label={props.t("extensions-setup-stored")}
            class="catalogue-form__provided-icon"
            role="img"
          >
            ✓
          </span>
        </Show>
      </div>
    </div>
  );
}

type EndpointFieldProps = {
  clears: Record<string, boolean>;
  field: EndpointFieldInfo;
  onEndpointChange: (change: EndpointDraftChange) => void;
  onEndpointClear: (change: EndpointClearChange) => void;
  t: TranslateFn;
  values: Record<string, string>;
};

/**
 * One confidential endpoint input with its clear control and status.
 *
 * The stored URL is never rendered: only its state appears, so a reload cannot
 * leak the value back to the browser.
 */
function EndpointField(props: EndpointFieldProps) {
  const cleared = () => props.clears[props.field.name] === true;
  return (
    <div class="catalogue-form">
      <label
        class="catalogue-form__label"
        for={`setup-endpoint-${props.field.name}`}
      >
        {props.field.prompt}
        <Show when={props.field.optional}>
          <span class="catalogue-form__optional">
            {" "}
            {props.t("extensions-setup-optional")}
          </span>
        </Show>
      </label>
      <div class="catalogue-form__row catalogue-form__row--indicator">
        <input
          autocomplete="off"
          class="catalogue-form__input"
          disabled={cleared()}
          id={`setup-endpoint-${props.field.name}`}
          inputmode="url"
          onInput={(event) =>
            props.onEndpointChange({
              name: props.field.name,
              value: event.currentTarget.value,
            })
          }
          placeholder={endpointPlaceholder(props.field, props.t)}
          spellcheck={false}
          type="url"
          value={props.values[props.field.name] ?? ""}
        />
        <Show when={props.field.state === "configured"}>
          <span
            aria-label={props.t("extensions-setup-stored")}
            class="catalogue-form__provided-icon"
            role="img"
          >
            ✓
          </span>
        </Show>
      </div>
      <Show when={props.field.state !== "missing"}>
        <label class="catalogue-form__check">
          <input
            checked={cleared()}
            onChange={(event) =>
              props.onEndpointClear({
                name: props.field.name,
                checked: event.currentTarget.checked,
              })
            }
            type="checkbox"
          />
          {props.t("extensions-setup-endpoint-clear")}
        </label>
      </Show>
      <Show
        when={props.field.state === "stale" || props.field.state === "corrupt"}
      >
        <p class="catalogue-form__warning" role="status">
          {props.t("extensions-setup-endpoint-attention")}
        </p>
      </Show>
    </div>
  );
}

export function ConfigurePanel(props: ConfigurePanelProps) {
  return (
    <aside class="catalogue-detail catalogue-detail--inline extensions-detail">
      <h3 class="catalogue-detail__title">
        {props.t("extensions-configure-title", {
          name: props.name,
        })}
      </h3>

      <For each={props.secrets}>
        {(field) => (
          <SecretField
            field={field}
            onSecretChange={props.onSecretChange}
            t={props.t}
            values={props.secretValues}
          />
        )}
      </For>

      <For each={props.endpoints}>
        {(field) => (
          <EndpointField
            clears={props.endpointClears}
            field={field}
            onEndpointChange={props.onEndpointChange}
            onEndpointClear={props.onEndpointClear}
            t={props.t}
            values={props.endpointValues}
          />
        )}
      </For>

      <Show
        when={
          props.loaded &&
          props.secrets.length === 0 &&
          props.endpoints.length === 0
        }
      >
        <p class="catalogue-panel__empty">{props.t("extensions-setup-none")}</p>
      </Show>

      <Show when={props.resultMessage}>
        <p aria-live="polite" class="catalogue-form__warning" role="status">
          {props.resultMessage}
        </p>
      </Show>

      <div class="dashboard-detail__actions">
        <button
          class="dashboard-detail__ghost"
          disabled={!props.canSave}
          type="button"
          onClick={() => props.onSave()}
        >
          {props.t("extensions-action-save")}
        </button>
        <button
          class="dashboard-detail__ghost dashboard-detail__ghost--danger"
          type="button"
          onClick={() => props.onCancel()}
        >
          {props.t("extensions-action-cancel")}
        </button>
      </div>
    </aside>
  );
}
