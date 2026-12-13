/**
 * @file Regression tests for the endpoint-set map built before submission.
 */

import { describe, expect, it } from "vitest";

import { endpointSetValues } from "@/components/extension-setup-panel";

describe("endpointSetValues", () => {
  it("keeps a prototype-named endpoint as an own data property", () => {
    const values: Record<string, string> = JSON.parse(
      '{"__proto__":"https://mail.example.com/caldav"}'
    );

    const set = endpointSetValues(values, {});

    expect(Object.hasOwn(set, "__proto__")).toBe(true);
    expect(Object.getOwnPropertyDescriptor(set, "__proto__")?.value).toBe(
      "https://mail.example.com/caldav"
    );
    expect(Object.getPrototypeOf(set)).toBe(Object.prototype);
  });

  it("omits blank values and names marked for clearing", () => {
    const set = endpointSetValues(
      {
        blank: "   ",
        cleared: "https://mail.example.com/caldav",
        kept: "https://mail.example.com/carddav",
      },
      { cleared: true }
    );

    expect(set).toEqual({ kept: "https://mail.example.com/carddav" });
  });
});
