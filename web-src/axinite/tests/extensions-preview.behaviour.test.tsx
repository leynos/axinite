/**
 * @file Behaviour tests for the extensions route (`ExtensionsPreview`): the
 * installed list, registry, setup and activation flows through controlled
 * responses from an in-process gateway.
 */

import { render, screen, waitFor, within } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it } from "vitest";

import { ExtensionsPreview } from "@/components/extensions-preview";
import { DEFAULT_LOCALE } from "@/lib/i18n/supported-locales";
import {
  createFirecrawlGateway,
  createSetupGateway,
  createTwoSetupGateway,
  rejectedSetupResponse,
} from "./support/extension-api-fixtures";
import { setupI18nTestHarness } from "./support/i18n-test-runtime";
import { TestProviders } from "./support/test-providers";

let gateway: ReturnType<typeof createFirecrawlGateway>;

beforeAll(async () => {
  await setupI18nTestHarness();
});

function renderExtensions(): void {
  render(() => (
    <TestProviders>
      <ExtensionsPreview />
    </TestProviders>
  ));
}

function configureButtons(): Promise<HTMLElement[]> {
  return screen.findAllByRole("button", { name: "Configure" });
}

describe("extensions preview behaviour", () => {
  beforeEach(async () => {
    gateway = createFirecrawlGateway();

    globalThis.localStorage.clear();
    document.documentElement.lang = "";
    document.documentElement.dir = "";
    const runtime = await import("@/lib/i18n/runtime");
    await runtime.default.changeLanguage(DEFAULT_LOCALE);
  });

  it("confirms removal and makes built-in wasm extensions installable again", async () => {
    const user = userEvent.setup();

    renderExtensions();

    expect(
      await screen.findByRole("table", { name: "Available WASM extensions" })
    ).toBeVisible();
    expect(screen.getByRole("columnheader", { name: "Name" })).toBeVisible();

    await screen.findByRole("button", { name: "Remove Firecrawl" });
    const firecrawlRow = screen.getByRole("row", {
      name: /Firecrawl Browser automation and retrieval toolkit\. Installed/,
    });
    expect(
      within(firecrawlRow).getByRole("button", { name: "Installed" })
    ).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Remove Firecrawl" }));

    const dialog = await screen.findByRole("alertdialog", {
      name: "Remove Firecrawl?",
    });
    expect(
      within(dialog).getByText(
        "Built-in WASM extensions become available to install again after removal."
      )
    ).toBeVisible();

    await user.click(
      within(dialog).getByRole("button", { name: "Remove extension" })
    );

    await waitFor(() => {
      expect(
        gateway.requests.some(
          (request) =>
            request.method === "POST" &&
            request.path === "/api/extensions/firecrawl/remove"
        )
      ).toBe(true);
    });
    await waitFor(() => {
      expect(
        screen.queryByRole("button", { name: "Remove Firecrawl" })
      ).toBeNull();
    });
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Install" })).toBeEnabled();
    });
  });

  it("renders endpoint controls and submits replacements and clears", async () => {
    const user = userEvent.setup();
    const setup = createSetupGateway();
    gateway = setup.gateway;

    renderExtensions();

    await user.click(await screen.findByRole("button", { name: "Configure" }));

    const calendar = await screen.findByLabelText("Calendar endpoint URL");
    expect(calendar).toHaveAttribute("type", "url");
    expect(calendar).toHaveAttribute(
      "placeholder",
      "(stored — enter a new URL to replace)"
    );
    expect(calendar).toHaveValue("");

    const contacts = screen.getByLabelText(/Contacts endpoint URL/u);
    expect(contacts).toHaveAttribute("placeholder", "Contacts endpoint URL");

    await user.type(calendar, "https://mail.example.com/caldav");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions).toHaveLength(1);
    });
    expect(setup.submissions[0]?.endpoints?.set).toEqual({
      calendar: "https://mail.example.com/caldav",
    });
    expect(setup.submissions[0]?.endpoints?.clear ?? []).toEqual([]);

    const clear = screen.getByRole("checkbox", { name: "Clear stored value" });
    await user.click(clear);
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions).toHaveLength(2);
    });
    expect(setup.submissions[1]?.endpoints?.clear).toEqual(["calendar"]);
    expect(setup.submissions[1]?.endpoints?.set ?? {}).toEqual({});
  });

  it("keeps unresolved values and explains an unknown state after a partial save", async () => {
    const user = userEvent.setup();
    const setup = createSetupGateway({
      success: false,
      message: "The stored setup state could not be verified.",
      activated: false,
      readiness_known: true,
      ready: false,
      outcomes: [{ field: "calendar", kind: "endpoint", outcome: "stored" }],
      endpoints: [
        {
          name: "calendar",
          kind: "caldav",
          prompt: "Calendar endpoint URL",
          optional: false,
          state: "configured",
        },
        {
          name: "contacts",
          kind: "carddav",
          prompt: "Contacts endpoint URL",
          optional: true,
          state: "missing",
        },
      ],
      blockers: [],
    });
    gateway = setup.gateway;

    renderExtensions();

    await user.click(await screen.findByRole("button", { name: "Configure" }));

    const calendar = await screen.findByLabelText("Calendar endpoint URL");
    const contacts = screen.getByLabelText(/Contacts endpoint URL/u);
    await user.type(calendar, "https://mail.example.com/caldav");
    await user.type(contacts, "https://mail.example.com/carddav");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions).toHaveLength(1);
    });
    await waitFor(() => {
      expect(calendar).toHaveValue("");
    });
    expect(contacts).toHaveValue("https://mail.example.com/carddav");
    expect(
      screen.getByText(/stored setup state could not be verified/u)
    ).toBeVisible();
  });

  it("masks secrets, clears them after saving, and keeps the outcome visible", async () => {
    const user = userEvent.setup();
    const setup = createSetupGateway();
    gateway = setup.gateway;

    renderExtensions();

    await user.click(await screen.findByRole("button", { name: "Configure" }));

    const secret = await screen.findByLabelText("API token");
    expect(secret).toHaveAttribute("type", "password");

    await user.type(secret, "s3cret-value");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions).toHaveLength(1);
    });
    expect(setup.submissions[0]?.secrets).toEqual({ token: "s3cret-value" });

    // The status refetch that follows a save must not erase the result the
    // user is reading, and the masked input must be empty again.
    await waitFor(() => {
      expect(screen.getByText("Extension setup saved.")).toBeTruthy();
    });
    expect(screen.getByLabelText("API token")).toHaveValue("");
  });

  it("does not carry a clear selection to another extension", async () => {
    const user = userEvent.setup();
    const setup = createTwoSetupGateway();
    gateway = setup.gateway;

    renderExtensions();

    const configure = await configureButtons();
    const jmapConfigure = configure[0];
    if (!jmapConfigure) {
      throw new Error("JMAP Configure button is missing");
    }
    await user.click(jmapConfigure);

    await screen.findByLabelText("Calendar endpoint URL");
    await user.click(
      screen.getByRole("checkbox", { name: "Clear stored value" })
    );
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    const reopened = await configureButtons();
    const otherConfigure = reopened[1];
    if (!otherConfigure) {
      throw new Error("Other Tool Configure button is missing");
    }
    await user.click(otherConfigure);
    await screen.findByLabelText("Calendar endpoint URL");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions.other).toHaveLength(1);
    });
    expect(setup.submissions.other[0]?.endpoints?.clear ?? []).toEqual([]);
    expect(setup.submissions.other[0]?.endpoints?.set ?? {}).toEqual({});
  });

  it("keeps every draft when the planner rejects the batch", async () => {
    const user = userEvent.setup();
    const setup = createSetupGateway(rejectedSetupResponse());
    gateway = setup.gateway;

    renderExtensions();

    await user.click(await screen.findByRole("button", { name: "Configure" }));

    const secret = await screen.findByLabelText("API token");
    const calendar = screen.getByLabelText("Calendar endpoint URL");
    await user.type(secret, "s3cret-value");
    await user.type(calendar, "https://mail.example.com/caldav");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions).toHaveLength(1);
    });
    await waitFor(() => {
      expect(screen.getByText(/Setup rejected: token_rejected/u)).toBeVisible();
    });
    expect(secret).toHaveValue("s3cret-value");
    expect(calendar).toHaveValue("https://mail.example.com/caldav");
  });

  it("clears only unchanged submitted values after a transport failure", async () => {
    const user = userEvent.setup();
    const gate = Promise.withResolvers<void>();
    const setup = createSetupGateway(undefined, {
      gate: gate.promise,
      status: 503,
    });
    gateway = setup.gateway;

    renderExtensions();

    await user.click(await screen.findByRole("button", { name: "Configure" }));

    const secret = await screen.findByLabelText("API token");
    const calendar = screen.getByLabelText("Calendar endpoint URL");
    const contacts = screen.getByLabelText(/Contacts endpoint URL/u);
    await user.type(secret, "s3cret-value");
    await user.type(calendar, "https://mail.example.com/caldav");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions).toHaveLength(1);
    });
    // An edit to an already submitted field made while the request is in
    // flight belongs to the user and must survive the failure.
    await user.clear(calendar);
    await user.type(calendar, "https://mail.example.com/edited");
    gate.resolve();

    await waitFor(() => {
      expect(
        screen.getByText(/Outcome unknown: gateway unavailable/u)
      ).toBeVisible();
    });
    expect(secret).toHaveValue("");
    expect(calendar).toHaveValue("https://mail.example.com/edited");
    expect(contacts).toHaveValue("");
  });
});
