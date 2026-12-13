/**
 * @file Property-based tests (fast-check) for `renderMarkdown`: whatever the
 * input, it may emit only an allow-listed set of attribute-free elements.
 */

import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { renderMarkdown } from "@/lib/markdown";

// The only elements `renderMarkdown` may emit (see markdown.ts), all without
// attributes.
const ALLOWED_ELEMENTS = new Set([
  "p",
  "strong",
  "em",
  "code",
  "pre",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "ul",
  "ol",
  "li",
  "table",
  "thead",
  "tbody",
  "tr",
  "th",
  "td",
]);

// Fragments weighted towards HTML and markdown metacharacters, so generated
// sources hit the escaping and every block and inline transform.
const FRAGMENT = fc.oneof(
  fc.constantFrom(
    "<",
    ">",
    "&",
    '"',
    "'",
    "`",
    "*",
    "**",
    "_",
    "#",
    "## ",
    "|",
    "| - |",
    "- ",
    "1. ",
    "\n",
    "\n\n",
    "[x](javascript:alert(1))",
    "<script>",
    "</p>",
    "<img src=x onerror=alert(1)>",
    "&lt;b&gt;",
    "javascript:"
  ),
  fc.string({ maxLength: 8 })
);
const SOURCE = fc
  .array(FRAGMENT, { maxLength: 24 })
  .map((fragments) => fragments.join(""));

// The chat view assigns renderMarkdown output to innerHTML, so these tests pin
// the escape-first invariant: every character of the source is HTML-escaped
// before the renderer adds its own fixed, attribute-free tags.
describe("renderMarkdown", () => {
  it.each([
    ["a script element", "<script>alert(1)</script>"],
    ["an event-handler attribute", '<img src=x onerror="alert(1)">'],
    ["a javascript: link", "[x](javascript:alert(1))"],
    ["markup inside a code span", "`<b onclick='x'>`"],
    ["markup inside a table cell", "| a |\n| - |\n| <iframe src=x> |"],
  ])("escapes %s", (_label, source) => {
    const html = renderMarkdown(source);
    // No element the renderer did not create, and no element with attributes.
    expect(html).not.toMatch(/<(script|img|iframe|a)\b/iu);
    expect(html).not.toMatch(/<[a-z][^>]*\s[a-z-]+=/iu);
  });

  it("still renders the supported markdown subset", () => {
    expect(renderMarkdown("**bold** and `code`")).toContain(
      "<strong>bold</strong> and <code>code</code>"
    );
  });

  it("only ever emits allow-listed, attribute-free elements", () => {
    fc.assert(
      fc.property(SOURCE, (source) => {
        const container = document.createElement("div");
        container.innerHTML = renderMarkdown(source);
        for (const element of container.querySelectorAll("*")) {
          expect(ALLOWED_ELEMENTS.has(element.localName)).toBe(true);
          expect(element.attributes.length).toBe(0);
        }
      }),
      { numRuns: 300, seed: 20_261_011 }
    );
  });

  it("renders fenced code verbatim without list or heading parsing", () => {
    const html = renderMarkdown("```\n- delete\n# heading\n```");

    expect(html).toContain("<pre><code>");
    expect(html).toContain("- delete");
    expect(html).not.toContain("<li>");
    expect(html).not.toContain("<h1>");
  });

  it("closes a fence only with a fence at least as long as the opener", () => {
    const html = renderMarkdown("````\n```\n- still code\n````\n- list item");

    expect(html).toContain("```");
    expect(html).toContain("- still code");
    expect(html).toContain("<li>list item</li>");
    expect(html).not.toContain("<li>still code</li>");
  });

  it("does not open a fence whose info string contains a backtick", () => {
    const html = renderMarkdown("```lang`x\n- list item");

    expect(html).not.toContain("<pre>");
    expect(html).toContain("<li>list item</li>");
  });

  it("recognises a fence indented up to three spaces", () => {
    const html = renderMarkdown("  ```\n- code\n  ```");

    expect(html).toContain("<pre><code>");
    expect(html).not.toContain("<li>");
  });

  it("allows a tilde in a tilde-fence info string", () => {
    const html = renderMarkdown("~~~lang~x\n- code\n~~~\n- list item");

    expect(html).toContain("- code");
    expect(html).not.toContain("<li>code</li>");
    expect(html).toContain("<li>list item</li>");
  });

  it("strips the opener indentation from fence content", () => {
    const html = renderMarkdown("  ```\n    indented\n  plain\n  ```");

    expect(html).toContain("  indented");
    expect(html).toContain("plain");
    expect(html).not.toContain("    indented");
  });

  it("consumes leading tab columns up to the opener indentation", () => {
    expect(renderMarkdown("  ```\n\tprint(1)\n  ```")).toBe(
      "<pre><code>\n  print(1)\n</code></pre>"
    );
  });

  it("leaves fence content untouched when the opener is not indented", () => {
    expect(renderMarkdown("```\n\tprint(1)\n```")).toBe(
      "<pre><code>\n\tprint(1)\n</code></pre>"
    );
  });

  it("preserves tabs after the leading indentation", () => {
    expect(renderMarkdown("  ```\n  a\tb\n  ```")).toBe(
      "<pre><code>\na\tb\n</code></pre>"
    );
  });

  it("parses tilde fences as code", () => {
    const html = renderMarkdown("~~~\n- code\n~~~\n- list item");

    expect(html).toContain("- code");
    expect(html).not.toContain("<li>code</li>");
    expect(html).toContain("<li>list item</li>");
  });

  it("keeps a fence line with trailing text inside the code block", () => {
    const html = renderMarkdown("```\n```Not a close\n- still code\n```");

    expect(html).toContain("```Not a close");
    expect(html).toContain("- still code");
    expect(html).not.toContain("<li>");
  });
});
