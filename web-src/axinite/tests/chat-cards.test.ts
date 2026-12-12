/**
 * @file Tests for the chat cards' URL safety helpers: only http(s) URLs may be
 * opened, and always in a `noopener` tab.
 */

import { afterEach, describe, expect, it, vi } from "vitest";

import {
  isHttpsUrl,
  isHttpUrl,
  openExternalUrl,
} from "@/components/chat-cards";

describe("isHttpUrl", () => {
  it("accepts absolute http and https URLs", () => {
    expect(isHttpUrl("https://example.test/oauth")).toBe(true);
    expect(isHttpUrl("http://example.test/callback")).toBe(true);
  });

  it("rejects javascript: URLs", () => {
    expect(isHttpUrl("javascript:alert(1)")).toBe(false);
  });

  it("rejects data:, file:, relative, and unparsable values", () => {
    expect(isHttpUrl("data:text/html,<h1>hi</h1>")).toBe(false);
    expect(isHttpUrl("file:///etc/passwd")).toBe(false);
    expect(isHttpUrl("/relative/path")).toBe(false);
    expect(isHttpUrl("not a url")).toBe(false);
    expect(isHttpUrl("")).toBe(false);
  });
});

describe("isHttpsUrl", () => {
  it("accepts only absolute https URLs", () => {
    expect(isHttpsUrl("https://example.test/oauth")).toBe(true);
    expect(isHttpsUrl("http://example.test/oauth")).toBe(false);
    expect(isHttpsUrl("javascript:alert(1)")).toBe(false);
    expect(isHttpsUrl("/relative/path")).toBe(false);
    expect(isHttpsUrl("")).toBe(false);
  });
});

describe("openExternalUrl", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("opens safe http(s) URLs in a new noopener tab", () => {
    const open = vi.spyOn(globalThis, "open").mockReturnValue(null);
    expect(openExternalUrl("https://example.test/oauth")).toBe(true);
    expect(open).toHaveBeenCalledWith(
      "https://example.test/oauth",
      "_blank",
      "noopener,noreferrer"
    );
  });

  it("refuses to open javascript: URLs", () => {
    const open = vi.spyOn(globalThis, "open").mockReturnValue(null);
    expect(openExternalUrl("javascript:alert(1)")).toBe(false);
    expect(open).not.toHaveBeenCalled();
  });
});
