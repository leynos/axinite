/**
 * @file The `/extensions` surface: installed extensions, registry search, install,
 * activate, remove, and secret setup, backed by `lib/api/extensions`. WASM
 * channels also get the activation stepper and pairing queue.
 */

import { AlertDialog } from "@kobalte/core/alert-dialog";
import {
  createMutation,
  createQuery,
  keepPreviousData,
  useQueryClient,
} from "@tanstack/solid-query";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  on,
  onCleanup,
  Show,
} from "solid-js";
import { isHttpsUrl, openExternalUrl } from "@/components/chat-cards";
import { ExtensionPairing } from "@/components/extension-pairing";
import {
  ConfigurePanel,
  clearedEndpointNames,
  collectOutcomeFields,
  endpointSetValues,
  outcomeSummary,
  type TranslateFn,
  withoutSubmittedClears,
  withoutSubmittedClearsFor,
  withoutSubmittedEntries,
  withoutSubmittedFields,
} from "@/components/extension-setup-panel";
import { WasmChannelStepper } from "@/components/wasm-channel-stepper";
import type {
  ExtensionInfo,
  ExtensionSetupRequest,
  ExtensionSetupSubmitResponse,
  SetupOutcomeInfo,
} from "@/lib/api/contracts";
import {
  activateExtension,
  fetchExtensionRegistry,
  fetchExtensionSetup,
  fetchExtensions,
  fetchExtensionTools,
  installExtension,
  removeExtension,
  submitExtensionSetup,
} from "@/lib/api/extensions";
import { useI18n } from "@/lib/i18n/provider";
import { capitalize, pascalCase } from "@/lib/string-case";

const KIND_CLASS = new Map<string, string>([
  ["grpcm", "pill pill--info"],
  ["mcp", "pill pill--success"],
  ["mcp_server", "pill pill--success"],
  ["wasm", "pill pill--warning"],
  ["wasm_tool", "pill pill--warning"],
  ["wasm_channel", "pill pill--warning"],
]);

const STATUS_CLASS = new Map<string, string>([
  ["active", "catalogue-status-dot catalogue-status-dot--active"],
  ["inactive", "catalogue-status-dot"],
]);

/**
 * The extension's runtime family, derived from its wire kind string.
 *
 * Collapsing the aliases once keeps every later comparison between values of
 * one closed set rather than between free-form strings.
 */
type ExtensionFamily = "mcp" | "wasm" | "relay" | "other";

/** An extension's wire kind, kept as one value rather than loose strings. */
class ExtensionKindValue {
  readonly text: string;

  constructor(text: string) {
    this.text = text;
  }

  family(): ExtensionFamily {
    switch (this.text) {
      case "mcp":
      case "mcp_server": {
        return "mcp";
      }
      case "wasm":
      case "wasm_tool":
      case "wasm_channel": {
        return "wasm";
      }
      case "channel_relay":
      case "relay": {
        return "relay";
      }
      default: {
        return "other";
      }
    }
  }

  matches(other: ExtensionKindValue): boolean {
    if (this.text === other.text) {
      return true;
    }
    const family = this.family();
    return family !== "other" && family === other.family();
  }
}

function extensionKind(kind: string): ExtensionKindValue {
  return new ExtensionKindValue(kind);
}

function kindMatchesRegistry(
  installedKind: ExtensionKindValue,
  registryKind: ExtensionKindValue
): boolean {
  return installedKind.matches(registryKind);
}

function tagList(extension: ExtensionInfo): string[] {
  const tags = [
    extension.active ? "actions" : "read",
    extension.authenticated ? "read_write" : "triggers",
  ];
  if (extension.has_auth) {
    tags.push("events");
  }
  return tags;
}

function tagLabel(t: TranslateFn, tag: string): string {
  return t(
    `extensions-tag-${pascalCase(tag)
      .replaceAll(/([A-Z])/g, "-$1")
      .toLowerCase()
      .replace(/^-/, "")}`
  );
}

function extensionDisplayName(extension: ExtensionInfo): string {
  return extension.display_name ?? extension.name;
}

function extensionKindLabel(t: TranslateFn, kind: ExtensionKindValue): string {
  switch (kind.family()) {
    case "mcp": {
      return t("extensions-kind-mcp");
    }
    case "wasm": {
      return t("extensions-kind-wasm");
    }
    default: {
      return capitalize(kind.text).toLowerCase();
    }
  }
}

function appendKeyCell(row: HTMLTableRowElement, text: string) {
  const cell = document.createElement("td");
  cell.className = "catalogue-list__key";
  cell.textContent = text;
  row.append(cell);
}

type TextCellSpec = {
  className: string;
  textClassName: string;
  text: string;
};

function appendTextCell(row: HTMLTableRowElement, spec: TextCellSpec) {
  const cell = document.createElement("td");
  cell.className = spec.className;
  const paragraph = document.createElement("p");
  paragraph.className = spec.textClassName;
  paragraph.textContent = spec.text;
  cell.append(paragraph);
  row.append(cell);
}

function renderRows(
  body: HTMLTableSectionElement | undefined,
  buildRows: () => HTMLTableRowElement[]
) {
  if (!body) {
    return;
  }

  body.replaceChildren(...buildRows());
}

function useTableBodyCleanup(
  getBody: () => HTMLTableSectionElement | undefined
) {
  onCleanup(() => {
    getBody()?.replaceChildren();
  });
}

type InstalledExtensionCardProps = {
  extension: ExtensionInfo;
  t: TranslateFn;
  onConfigure: (name: string) => void;
  onToggleActive: (name: string) => void;
  onRequestRemove: (name: string) => void;
  onPairingApproved: () => void;
};

function InstalledExtensionCard(props: InstalledExtensionCardProps) {
  return (
    <article class="catalogue-card extensions-card">
      <div class="catalogue-card__header">
        <div class="catalogue-card__title-wrap">
          <h4 class="catalogue-card__title">
            {extensionDisplayName(props.extension)}
          </h4>
          <span
            class={KIND_CLASS.get(props.extension.kind) ?? "pill pill--neutral"}
          >
            {extensionKindLabel(props.t, extensionKind(props.extension.kind))}
          </span>
        </div>
        <div class="catalogue-card__meta">
          <span>
            {props.extension.version ?? props.t("extensions-version-preview")}
          </span>
          <span
            class={
              props.extension.active
                ? STATUS_CLASS.get("active")
                : STATUS_CLASS.get("inactive")
            }
          />
        </div>
      </div>

      <p class="catalogue-card__path">
        {props.extension.url ?? props.t("extensions-url-local")}
      </p>
      <p class="catalogue-card__body">{props.extension.description}</p>

      <Show when={props.extension.kind === "wasm_channel"}>
        <WasmChannelStepper
          activationStatus={props.extension.activation_status}
        />
      </Show>

      <div class="catalogue-card__tags">
        <For each={tagList(props.extension)}>
          {(tag) => (
            <span class="pill pill--neutral">{tagLabel(props.t, tag)}</span>
          )}
        </For>
      </div>

      <div class="catalogue-card__actions">
        <button
          class="catalogue-card__action"
          onClick={() => props.onConfigure(props.extension.name)}
          type="button"
        >
          {props.t("extensions-action-configure")}
        </button>
        <button
          class="catalogue-card__action"
          onClick={() => props.onToggleActive(props.extension.name)}
          type="button"
        >
          {props.extension.active
            ? props.t("extensions-action-disable")
            : props.t("extensions-action-activate")}
        </button>
        <button
          aria-label={props.t("extensions-action-remove-label", {
            name: extensionDisplayName(props.extension),
          })}
          class="catalogue-card__action"
          onClick={() => props.onRequestRemove(props.extension.name)}
          type="button"
        >
          {props.t("extensions-action-remove")}
        </button>
      </div>

      <Show when={props.extension.kind === "wasm_channel"}>
        <ExtensionPairing
          channel={props.extension.name}
          onApproved={props.onPairingApproved}
        />
      </Show>
    </article>
  );
}

type RegistrySearchPanelProps = {
  t: TranslateFn;
  query: string;
  onQueryInput: (value: string) => void;
  bodyRef: (element: HTMLTableSectionElement) => void;
};

function RegistrySearchPanel(props: RegistrySearchPanelProps) {
  return (
    <section class="catalogue-panel">
      <div class="catalogue-panel__mark">{props.t("extensions-wasm-mark")}</div>
      <div class="catalogue-panel__content">
        <h3 class="catalogue-panel__title">
          {props.t("extensions-wasm-title")}
        </h3>
        <div class="catalogue-form">
          <label class="catalogue-form__label" for="extensions-registry-search">
            {props.t("extensions-registry-label")}
          </label>
          <div class="catalogue-form__row">
            <input
              class="catalogue-form__input"
              id="extensions-registry-search"
              onInput={(event) => props.onQueryInput(event.currentTarget.value)}
              placeholder={props.t("extensions-wasm-placeholder")}
              type="text"
              value={props.query}
            />
          </div>
        </div>
        <div class="catalogue-table-wrap">
          <table class="catalogue-list catalogue-list--extensions">
            <caption class="catalogue-table__caption">
              {props.t("extensions-wasm-title")}
            </caption>
            <thead>
              <tr class="catalogue-list__row">
                <th class="catalogue-list__content" scope="col">
                  {props.t("routines-column-name")}
                </th>
                <th class="catalogue-list__content" scope="col">
                  {props.t("extensions-column-description")}
                </th>
                <th class="catalogue-list__action" scope="col">
                  {props.t("routines-column-action")}
                </th>
              </tr>
            </thead>
            <tbody ref={props.bodyRef} />
          </table>
        </div>
      </div>
    </section>
  );
}

type McpServerPanelProps = {
  t: TranslateFn;
  hasExtensions: boolean;
  serverName: string;
  onServerNameInput: (value: string) => void;
  onAddServer: () => void;
  bodyRef: (element: HTMLTableSectionElement) => void;
};

function McpServerPanel(props: McpServerPanelProps) {
  return (
    <section class="catalogue-panel">
      <div class="catalogue-panel__mark">{props.t("extensions-mcp-mark")}</div>
      <div class="catalogue-panel__content">
        <h3 class="catalogue-panel__title">
          {props.t("extensions-mcp-title")}
        </h3>
        <Show
          when={props.hasExtensions}
          fallback={
            <p class="catalogue-panel__empty">
              {props.t("extensions-mcp-empty")}
            </p>
          }
        >
          <div class="catalogue-table-wrap">
            <table class="catalogue-list catalogue-list--extensions">
              <caption class="catalogue-table__caption">
                {props.t("extensions-mcp-title")}
              </caption>
              <thead>
                <tr class="catalogue-list__row">
                  <th class="catalogue-list__key" scope="col">
                    {props.t("routines-column-name")}
                  </th>
                  <th class="catalogue-list__content" scope="col">
                    {props.t("extensions-column-endpoint")}
                  </th>
                </tr>
              </thead>
              <tbody ref={props.bodyRef} />
            </table>
          </div>
        </Show>
        <h4 class="catalogue-panel__subtitle">
          {props.t("extensions-mcp-add-title")}
        </h4>
        <div class="catalogue-form">
          <label class="catalogue-form__label" for="mcp-server-name">
            {props.t("extensions-mcp-field-label")}
          </label>
          <div class="catalogue-form__row">
            <input
              class="catalogue-form__input"
              id="mcp-server-name"
              onInput={(event) =>
                props.onServerNameInput(event.currentTarget.value)
              }
              placeholder={props.t("extensions-mcp-placeholder")}
              type="text"
              value={props.serverName}
            />
          </div>
        </div>
        <button
          class="catalogue-form__button"
          type="button"
          onClick={() => props.onAddServer()}
        >
          {props.t("extensions-mcp-action")}
        </button>
      </div>
    </section>
  );
}

type ExtensionToolsSectionProps = {
  t: TranslateFn;
  bodyRef: (element: HTMLTableSectionElement) => void;
};

function ExtensionToolsSection(props: ExtensionToolsSectionProps) {
  return (
    <section class="catalogue-section catalogue-section--bare">
      <div class="catalogue-section__header extensions-preview__section-header">
        <div>
          <h3 class="catalogue-section__title">
            {props.t("extensions-tools-title")}
          </h3>
          <p class="catalogue-section__body">
            {props.t("page-extensions-guardrail")}
          </p>
        </div>
      </div>

      <div class="catalogue-table-wrap">
        <table class="catalogue-list catalogue-list--extensions">
          <caption class="catalogue-table__caption">
            {props.t("extensions-tools-title")}
          </caption>
          <thead>
            <tr class="catalogue-list__row">
              <th class="catalogue-list__key" scope="col">
                {props.t("extensions-column-tool")}
              </th>
              <th class="catalogue-list__content" scope="col">
                {props.t("extensions-tools-source-label")}
              </th>
              <th class="catalogue-list__content" scope="col">
                {props.t("extensions-column-description")}
              </th>
            </tr>
          </thead>
          <tbody ref={props.bodyRef} />
        </table>
      </div>
    </section>
  );
}

type RemoveExtensionDialogProps = {
  t: TranslateFn;
  extension: ExtensionInfo | null;
  showReinstallHint: boolean;
  isRemoving: boolean;
  onOpenChange: (open: boolean) => void;
  onConfirm: (name: string) => void;
};

function RemoveExtensionDialog(props: RemoveExtensionDialogProps) {
  return (
    <AlertDialog
      onOpenChange={(open) => props.onOpenChange(open)}
      open={props.extension !== null}
    >
      <AlertDialog.Portal>
        <AlertDialog.Overlay class="dialog-overlay" />
        <Show when={props.extension}>
          {(extension) => (
            <AlertDialog.Content class="dialog-surface extensions-remove-dialog">
              <AlertDialog.Title class="dialog-title">
                {props.t("extensions-remove-title", {
                  name: extensionDisplayName(extension()),
                })}
              </AlertDialog.Title>
              <AlertDialog.Description class="dialog-description">
                {props.t("extensions-remove-description", {
                  name: extensionDisplayName(extension()),
                })}
              </AlertDialog.Description>
              <Show when={props.showReinstallHint}>
                <p class="dialog-description">
                  {props.t("extensions-remove-reinstall-hint")}
                </p>
              </Show>
              <div class="dashboard-detail__actions extensions-remove-dialog__actions">
                <button
                  class="dashboard-detail__ghost"
                  disabled={props.isRemoving}
                  onClick={() => props.onConfirm(extension().name)}
                  type="button"
                >
                  {props.t("extensions-remove-confirm")}
                </button>
                <AlertDialog.CloseButton
                  class="dashboard-detail__ghost dashboard-detail__ghost--danger"
                  disabled={props.isRemoving}
                >
                  {props.t("extensions-action-cancel")}
                </AlertDialog.CloseButton>
              </div>
            </AlertDialog.Content>
          )}
        </Show>
      </AlertDialog.Portal>
    </AlertDialog>
  );
}

/**
 * Manages extension and MCP discovery, installation, configuration, pairing
 * and removal.
 */
export const ExtensionsPreview = () => {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const [configuringName, setConfiguringName] = createSignal<string>();
  const [pendingRemovalName, setPendingRemovalName] = createSignal<string>();
  const [registryQuery, setRegistryQuery] = createSignal("");
  const [mcpServerName, setMcpServerName] = createSignal("");
  const [setupValues, setSetupValues] = createSignal<Record<string, string>>(
    {}
  );
  const [endpointValues, setEndpointValues] = createSignal<
    Record<string, string>
  >({});
  const [endpointClears, setEndpointClears] = createSignal<
    Record<string, boolean>
  >({});
  const [setupMessage, setSetupMessage] = createSignal<string>();
  let registryBodyRef: HTMLTableSectionElement | undefined;
  let mcpBodyRef: HTMLTableSectionElement | undefined;
  let toolsBodyRef: HTMLTableSectionElement | undefined;

  const extensions = createQuery(() => ({
    queryKey: ["extensions", "list"],
    queryFn: fetchExtensions,
  }));

  const tools = createQuery(() => ({
    queryKey: ["extensions", "tools"],
    queryFn: fetchExtensionTools,
  }));

  const registry = createQuery(() => ({
    queryKey: ["extensions", "registry", registryQuery().trim()],
    queryFn: () => fetchExtensionRegistry(registryQuery().trim()),
  }));

  const mcpExtensions = createMemo(
    () =>
      extensions.data?.extensions.filter(
        (extension) => extensionKind(extension.kind).family() === "mcp"
      ) ?? []
  );

  const activeExtension = createMemo<ExtensionInfo | null>(
    () =>
      extensions.data?.extensions.find(
        (extension) => extension.name === configuringName()
      ) ?? null
  );

  const pendingRemovalExtension = createMemo<ExtensionInfo | null>(
    () =>
      extensions.data?.extensions.find(
        (extension) => extension.name === pendingRemovalName()
      ) ?? null
  );

  const pendingRemovalWasmRegistryEntry = createMemo(() => {
    const extension = pendingRemovalExtension();
    if (!extension) {
      return null;
    }

    return (
      registry.data?.entries.find(
        (entry) =>
          entry.name === extension.name &&
          kindMatchesRegistry(
            extensionKind(extension.kind),
            extensionKind(entry.kind)
          ) &&
          extensionKind(entry.kind).family() === "wasm"
      ) ?? null
    );
  });

  const setup = createQuery(() => ({
    queryKey: ["extensions", "setup", configuringName()],
    queryFn: () => fetchExtensionSetup(configuringName() ?? ""),
    enabled: configuringName() !== undefined,
    placeholderData: keepPreviousData,
  }));

  // Opening a different extension starts a fresh draft. With
  // `keepPreviousData` the previous extension's schema can still be in
  // `setup.data`, so the drafts and clear selections must be reset here
  // rather than only when the data changes; otherwise a clear chosen for A
  // would be submitted with B's save. The outcome message is cleared here too,
  // while a status refetch after a submission leaves it in place.
  createEffect(
    on(
      configuringName,
      () => {
        setupPanelGeneration += 1;
        setSetupValues({});
        setEndpointValues({});
        setEndpointClears({});
        setSetupMessage(undefined);
      },
      { defer: true }
    )
  );

  const activeSetup = createMemo(() => {
    const data = setup.data;
    return data && data.name === configuringName() ? data : undefined;
  });

  // Initialize drafts when the selected extension's field set arrives or
  // changes. A status refetch with the same fields must not erase a form the
  // user is still filling in.
  let initializedSetupKey: string | undefined;
  createEffect(() => {
    const data = activeSetup();
    if (!data) {
      return;
    }
    const key = [
      data.name,
      data.secrets.map((field) => field.name).join(","),
      data.endpoints.map((field) => field.name).join(","),
    ].join("|");
    if (key === initializedSetupKey) {
      return;
    }
    initializedSetupKey = key;
    setSetupValues(
      Object.fromEntries(data.secrets.map((field) => [field.name, ""]))
    );
    setEndpointValues(
      Object.fromEntries(data.endpoints.map((field) => [field.name, ""]))
    );
    setEndpointClears({});
  });

  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: ["extensions"] });
  };

  const installMutation = createMutation(() => ({
    mutationFn: (name: string) => installExtension({ name }),
    onSuccess: refresh,
  }));

  const activateMutation = createMutation(() => ({
    mutationFn: (name: string) => activateExtension(name),
    onSuccess: refresh,
  }));

  const removeMutation = createMutation(() => ({
    mutationFn: (name: string) => removeExtension(name),
    onSuccess: (_, name) => {
      if (configuringName() === name) {
        setConfiguringName(undefined);
      }
      setPendingRemovalName(undefined);
      refresh();
    },
  }));

  type SetupDraft = {
    secretValues: Record<string, string>;
    endpointValues: Record<string, string>;
    endpointClears: Record<string, boolean>;
  };

  type SetupSubmission = {
    name: string;
    draft: SetupDraft;
    generation: number;
  };

  // Incremented whenever the configure panel is opened or closed, so a
  // completion for a previous instance cannot touch a reopened panel.
  let setupPanelGeneration = 0;

  /** Capture the current drafts as one immutable submission payload. */
  const captureDraft = (): SetupDraft => ({
    secretValues: setupValues(),
    endpointValues: endpointValues(),
    endpointClears: endpointClears(),
  });

  /** Clear only fields whose outcome the server settled. */
  const clearSettledDraft = (
    draft: SetupDraft,
    outcomes: SetupOutcomeInfo[]
  ) => {
    const settledSecrets = collectOutcomeFields(
      outcomes,
      (outcome) =>
        outcome.kind === "secret" &&
        (outcome.outcome === "stored" || outcome.outcome === "kept")
    );
    const settledEndpoints = collectOutcomeFields(
      outcomes,
      (outcome) =>
        outcome.kind === "endpoint" &&
        outcome.outcome !== "failed" &&
        outcome.outcome !== "indeterminate" &&
        outcome.outcome !== "skipped"
    );
    const clearedEndpoints = collectOutcomeFields(
      outcomes,
      (outcome) => outcome.kind === "endpoint" && outcome.outcome === "cleared"
    );
    setSetupValues((current) =>
      withoutSubmittedFields(current, draft.secretValues, settledSecrets)
    );
    setEndpointValues((current) =>
      withoutSubmittedFields(current, draft.endpointValues, settledEndpoints)
    );
    setEndpointClears((current) =>
      withoutSubmittedClearsFor(current, draft.endpointClears, clearedEndpoints)
    );
  };

  /** Clear the submitted entries that are still unchanged, keeping edits. */
  const clearSubmittedDraft = (draft: SetupDraft) => {
    setSetupValues((current) =>
      withoutSubmittedEntries(current, draft.secretValues)
    );
    setEndpointValues((current) =>
      withoutSubmittedEntries(current, draft.endpointValues)
    );
    setEndpointClears((current) =>
      withoutSubmittedClears(current, draft.endpointClears)
    );
  };

  const setupPanelIsCurrent = (submission: SetupSubmission) =>
    configuringName() === submission.name &&
    setupPanelGeneration === submission.generation;

  const applySetupSuccess = (
    result: ExtensionSetupSubmitResponse,
    submission: SetupSubmission
  ) => {
    // Refresh even when the user moved on, so re-opening the extension
    // shows the saved state rather than stale pre-save data.
    refresh();
    if (!setupPanelIsCurrent(submission)) return;
    setSetupMessage(outcomeSummary(result, t));
    if (result.auth_url && isHttpsUrl(result.auth_url)) {
      openExternalUrl(result.auth_url);
    }
    // A rejected batch wrote nothing; keep the user's input. A partial
    // result may have committed some fields, so clear only the ones the
    // server settled.
    if (result.success) {
      clearSubmittedDraft(submission.draft);
    } else if (result.outcomes.length > 0) {
      clearSettledDraft(submission.draft, result.outcomes);
    }
  };

  const applySetupError = (error: Error, submission: SetupSubmission) => {
    refresh();
    if (!setupPanelIsCurrent(submission)) return;
    // A transport error leaves the stored state unknown. Clear only the
    // drafts that were submitted; edits made while the request was in
    // flight are the user's and are kept.
    clearSubmittedDraft(submission.draft);
    setSetupMessage(
      t("extensions-setup-outcome-unknown-detail", {
        detail: error.message,
      })
    );
  };

  const setupMutation = createMutation(() => ({
    // The draft is captured when the user saves, so a mutation paused
    // offline resumes with the values that were actually submitted.
    mutationFn: ({ name, draft }: SetupSubmission) => {
      const request: ExtensionSetupRequest = {
        secrets: draft.secretValues,
        endpoints: {
          set: endpointSetValues(draft.endpointValues, draft.endpointClears),
          clear: clearedEndpointNames(draft.endpointClears),
        },
      };
      return submitExtensionSetup(name, request);
    },
    onSuccess: applySetupSuccess,
    onError: applySetupError,
  }));

  const addMcpServer = () => {
    const name = mcpServerName().trim();
    if (name) {
      installMutation.mutate(name);
      setMcpServerName("");
    }
  };

  const handleRemoveDialogOpenChange = (open: boolean) => {
    if (!open && !removeMutation.isPending) {
      setPendingRemovalName(undefined);
    }
  };

  createEffect(() => {
    renderRows(registryBodyRef, () =>
      (registry.data?.entries ?? []).map((entry) => {
        const row = document.createElement("tr");
        row.className = "catalogue-list__row";

        appendTextCell(row, {
          className: "catalogue-list__content",
          textClassName: "catalogue-list__source",
          text: entry.display_name,
        });
        appendTextCell(row, {
          className: "catalogue-list__content",
          textClassName: "catalogue-list__body",
          text: entry.description,
        });

        const actionCell = document.createElement("td");
        actionCell.className = "catalogue-list__action";
        const actionButton = document.createElement("button");
        actionButton.className = "catalogue-card__action";
        actionButton.type = "button";
        actionButton.disabled = entry.installed;
        actionButton.textContent = entry.installed
          ? t("extensions-action-installed")
          : t("extensions-action-install");
        actionButton.addEventListener("click", () =>
          installMutation.mutate(entry.name)
        );
        actionCell.append(actionButton);
        row.append(actionCell);

        return row;
      })
    );
  });

  createEffect(() => {
    renderRows(mcpBodyRef, () =>
      mcpExtensions().map((extension) => {
        const row = document.createElement("tr");
        row.className = "catalogue-list__row";
        appendKeyCell(row, extension.display_name ?? extension.name);
        appendTextCell(row, {
          className: "catalogue-list__content",
          textClassName: "catalogue-list__source",
          text: extension.url ?? t("extensions-url-local"),
        });
        return row;
      })
    );
  });

  createEffect(() => {
    renderRows(toolsBodyRef, () =>
      (tools.data?.tools ?? []).map((tool) => {
        const row = document.createElement("tr");
        row.className = "catalogue-list__row";
        appendKeyCell(row, tool.name);
        appendTextCell(row, {
          className: "catalogue-list__content",
          textClassName: "catalogue-list__source",
          text: tool.name.includes("_")
            ? t("extensions-tool-source-mock")
            : t("extensions-tool-source-core"),
        });
        appendTextCell(row, {
          className: "catalogue-list__content",
          textClassName: "catalogue-list__body",
          text: tool.description,
        });
        return row;
      })
    );
  });

  useTableBodyCleanup(() => registryBodyRef);
  useTableBodyCleanup(() => mcpBodyRef);
  useTableBodyCleanup(() => toolsBodyRef);

  return (
    <section class="route-preview route-preview--catalogue route-preview--extensions">
      <div aria-hidden="true" class="route-preview__watermark">
        {t("extensions-watermark")}
      </div>

      <div class="catalogue-preview catalogue-preview--extensions">
        <header class="route-preview__intro catalogue-preview__intro extensions-preview__intro">
          <h2 class="route-preview__title">{t("route-extensions-label")}</h2>
          <p class="route-preview__summary">{t("page-extensions-summary")}</p>
        </header>

        <section class="catalogue-section catalogue-section--bare">
          <div class="catalogue-section__header extensions-preview__section-header">
            <div>
              <h3 class="catalogue-section__title">
                {t("extensions-installed-title")}
              </h3>
              <p class="catalogue-section__body">
                {t("page-extensions-agenda")}
              </p>
            </div>
          </div>

          <div class="catalogue-grid catalogue-grid--extensions">
            <For each={extensions.data?.extensions ?? []}>
              {(extension) => (
                <InstalledExtensionCard
                  extension={extension}
                  onConfigure={(name) => setConfiguringName(name)}
                  onPairingApproved={refresh}
                  onRequestRemove={(name) => setPendingRemovalName(name)}
                  onToggleActive={(name) => activateMutation.mutate(name)}
                  t={t}
                />
              )}
            </For>
          </div>

          <Show when={activeExtension()}>
            {(extension) => (
              <ConfigurePanel
                canSave={
                  activeSetup() !== undefined && !setupMutation.isPending
                }
                loaded={activeSetup() !== undefined}
                endpointClears={endpointClears()}
                endpoints={activeSetup()?.endpoints ?? []}
                endpointValues={endpointValues()}
                name={extension().name}
                onCancel={() => setConfiguringName(undefined)}
                onEndpointChange={(change) =>
                  setEndpointValues((current) => ({
                    ...current,
                    [change.name]: change.value,
                  }))
                }
                onEndpointClear={(change) =>
                  setEndpointClears((current) => ({
                    ...current,
                    [change.name]: change.checked,
                  }))
                }
                onSave={() =>
                  setupMutation.mutate({
                    name: extension().name,
                    draft: captureDraft(),
                    generation: setupPanelGeneration,
                  })
                }
                onSecretChange={(change) =>
                  setSetupValues((current) => ({
                    ...current,
                    [change.name]: change.value,
                  }))
                }
                resultMessage={setupMessage()}
                secrets={activeSetup()?.secrets ?? []}
                secretValues={setupValues()}
                t={t}
              />
            )}
          </Show>
        </section>

        <div class="catalogue-panel-grid catalogue-panel-grid--extensions">
          <RegistrySearchPanel
            bodyRef={(element) => {
              registryBodyRef = element;
            }}
            onQueryInput={(value) => setRegistryQuery(value)}
            query={registryQuery()}
            t={t}
          />

          <McpServerPanel
            bodyRef={(element) => {
              mcpBodyRef = element;
            }}
            hasExtensions={mcpExtensions().length > 0}
            onAddServer={addMcpServer}
            onServerNameInput={(value) => setMcpServerName(value)}
            serverName={mcpServerName()}
            t={t}
          />
        </div>

        <ExtensionToolsSection
          bodyRef={(element) => {
            toolsBodyRef = element;
          }}
          t={t}
        />

        <RemoveExtensionDialog
          extension={pendingRemovalExtension()}
          isRemoving={removeMutation.isPending}
          onConfirm={(name) => removeMutation.mutate(name)}
          onOpenChange={handleRemoveDialogOpenChange}
          showReinstallHint={pendingRemovalWasmRegistryEntry() !== null}
          t={t}
        />
      </div>
    </section>
  );
};
