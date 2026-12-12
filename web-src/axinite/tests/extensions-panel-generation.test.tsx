/**
 * @file Regression tests for panel-generation guards on late setup responses.
 */

import { render, screen, waitFor } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it } from "vitest";

import { ExtensionsPreview } from "@/components/extensions-preview";
import { DEFAULT_LOCALE } from "@/lib/i18n/supported-locales";
import { createTwoSetupGateway } from "./support/extension-api-fixtures";
import { setupI18nTestHarness } from "./support/i18n-test-runtime";
import { TestProviders } from "./support/test-providers";

function configureButtons(): Promise<HTMLElement[]> {
  return screen.findAllByRole("button", { name: "Configure" });
}

beforeAll(async () => {
  await setupI18nTestHarness();
});

describe("extensions panel generation", () => {
  beforeEach(async () => {
    globalThis.localStorage.clear();
    document.documentElement.lang = "";
    document.documentElement.dir = "";
    const runtime = await import("@/lib/i18n/runtime");
    await runtime.default.changeLanguage(DEFAULT_LOCALE);
  });

  it("ignores a late submission for a panel the user has left", async () => {
    const user = userEvent.setup();
    const gate = Promise.withResolvers<void>();
    const setup = createTwoSetupGateway(gate.promise);

    render(() => (
      <TestProviders>
        <ExtensionsPreview />
      </TestProviders>
    ));

    const configure = await screen.findAllByRole("button", {
      name: "Configure",
    });
    const jmapConfigure = configure[0];
    if (!jmapConfigure) {
      throw new Error("JMAP Configure button is missing");
    }
    await user.click(jmapConfigure);
    const secret = await screen.findByLabelText("API token");
    await user.type(secret, "s3cret-value");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions.jmap).toHaveLength(1);
    });
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    const reopened = await screen.findAllByRole("button", {
      name: "Configure",
    });
    const otherConfigure = reopened[1];
    if (!otherConfigure) {
      throw new Error("Other Tool Configure button is missing");
    }
    await user.click(otherConfigure);
    const otherSecret = await screen.findByLabelText("API token");

    gate.resolve();
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
    });

    expect(otherSecret).toHaveValue("");
    expect(screen.queryByText("Extension setup saved.")).toBeNull();
  });

  it("ignores a late submission for the same extension after a reopen", async () => {
    const user = userEvent.setup();
    const gate = Promise.withResolvers<void>();
    const setup = createTwoSetupGateway(gate.promise);

    render(() => (
      <TestProviders>
        <ExtensionsPreview />
      </TestProviders>
    ));

    const configure = await configureButtons();
    const jmapConfigure = configure[0];
    if (!jmapConfigure) {
      throw new Error("JMAP Configure button is missing");
    }
    await user.click(jmapConfigure);
    const secret = await screen.findByLabelText("API token");
    await user.type(secret, "s3cret-value");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(setup.submissions.jmap).toHaveLength(1);
    });
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    const reopened = await configureButtons();
    const jmapAgain = reopened[0];
    if (!jmapAgain) {
      throw new Error("JMAP Configure button is missing after reopen");
    }
    await user.click(jmapAgain);
    const draft = await screen.findByLabelText("API token");
    await user.type(draft, "draft-value");

    gate.resolve();
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
    });

    expect(draft).toHaveValue("draft-value");
    expect(screen.queryByText("Extension setup saved.")).toBeNull();
  });
});
